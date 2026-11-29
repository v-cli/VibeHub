//! Privacy-first automation scheduler and controlled workflow orchestration.
//!
//! Automation is disabled by default. The scheduler never executes shell text:
//! definitions reference registered [`AutomationCapability`] values and are
//! revalidated before every dispatch. Write/network capabilities carry explicit
//! authorization bindings so a persisted definition cannot silently gain power
//! after an application restart.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const DEFAULT_DISABLE_AFTER_FAILURES: u32 = 5;
pub const DEFAULT_MAX_CATCH_UP_RUNS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationCapability {
    Scan,
    Status,
    Doctor,
    Diff,
    Snapshot,
    /// Local-only confirmed-profile sync. This capability never implies commit,
    /// push, release, bidirectional writes, delete propagation, or mirror.
    Sync,
    GitStatus,
    Push,
}

impl AutomationCapability {
    pub fn is_read_only(self) -> bool {
        matches!(
            self,
            Self::Scan | Self::Status | Self::Doctor | Self::Diff | Self::GitStatus
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ScheduleSpec {
    Interval {
        every_seconds: u64,
    },
    /// A deliberately small cron-like form: local hour/minute and optional ISO
    /// weekdays (Monday=1..Sunday=7). It is deterministic without platform
    /// timezone databases; `timezone_offset_minutes` supplies the fixed zone.
    Daily {
        hour: u8,
        minute: u8,
        weekdays: Vec<u8>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedRunPolicy {
    Skip,
    RunOnce,
    CatchUp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowFailurePolicy {
    Stop,
    Continue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushAuthorization {
    pub remote: String,
    pub branch: String,
    pub identity_id: String,
    pub allow_automatic_push: bool,
    /// Must always be false. This field is persisted to make policy inspection
    /// explicit and to reject tampered/forward-incompatible definitions.
    pub force: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationAuthorization {
    pub allow_snapshot: bool,
    pub approved_sync_profile_id: Option<String>,
    pub push: Option<PushAuthorization>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStepDefinition {
    pub id: String,
    pub capability: AutomationCapability,
    pub resource_key: String,
    pub failure_policy: WorkflowFailurePolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationDefinition {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub schedule: ScheduleSpec,
    pub timezone_offset_minutes: i16,
    pub missed_run_policy: MissedRunPolicy,
    pub max_catch_up_runs: u32,
    pub max_concurrent_runs: u32,
    pub disable_after_failures: u32,
    pub consecutive_failures: u32,
    pub backoff_until_ms: Option<u64>,
    pub last_scheduled_at_ms: Option<u64>,
    pub next_run_at_ms: u64,
    pub authorization: AutomationAuthorization,
    pub steps: Vec<WorkflowStepDefinition>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

impl AutomationDefinition {
    pub fn disabled(
        id: impl Into<String>,
        name: impl Into<String>,
        schedule: ScheduleSpec,
        steps: Vec<WorkflowStepDefinition>,
        now_ms: u64,
    ) -> Result<Self, AutomationError> {
        let next_run_at_ms = next_after(&schedule, 0, now_ms)?;
        let definition = Self {
            id: id.into(),
            name: name.into(),
            enabled: false,
            schedule,
            timezone_offset_minutes: 0,
            missed_run_policy: MissedRunPolicy::RunOnce,
            max_catch_up_runs: DEFAULT_MAX_CATCH_UP_RUNS,
            max_concurrent_runs: 1,
            disable_after_failures: DEFAULT_DISABLE_AFTER_FAILURES,
            consecutive_failures: 0,
            backoff_until_ms: None,
            last_scheduled_at_ms: None,
            next_run_at_ms,
            authorization: AutomationAuthorization::default(),
            steps,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };
        definition.validate()?;
        Ok(definition)
    }

    pub fn validate(&self) -> Result<(), AutomationError> {
        if self.id.trim().is_empty() || self.name.trim().is_empty() || self.steps.is_empty() {
            return Err(AutomationError::InvalidDefinition(
                "automation id, name and steps are required".into(),
            ));
        }
        validate_schedule(&self.schedule)?;
        if !(-14 * 60..=14 * 60).contains(&self.timezone_offset_minutes) {
            return Err(AutomationError::InvalidDefinition(
                "timezone offset is outside the supported range".into(),
            ));
        }
        if self.max_catch_up_runs == 0
            || self.max_concurrent_runs == 0
            || self.disable_after_failures == 0
        {
            return Err(AutomationError::InvalidDefinition(
                "automation limits must be greater than zero".into(),
            ));
        }
        let mut ids = BTreeSet::new();
        for step in &self.steps {
            if step.id.trim().is_empty()
                || step.resource_key.trim().is_empty()
                || !ids.insert(step.id.as_str())
            {
                return Err(AutomationError::InvalidDefinition(
                    "workflow step ids and resource keys must be unique and non-empty".into(),
                ));
            }
            validate_capability(step.capability, &self.authorization)?;
        }
        Ok(())
    }
}

fn validate_capability(
    capability: AutomationCapability,
    authorization: &AutomationAuthorization,
) -> Result<(), AutomationError> {
    match capability {
        capability if capability.is_read_only() => Ok(()),
        AutomationCapability::Snapshot if authorization.allow_snapshot => Ok(()),
        AutomationCapability::Snapshot => Err(AutomationError::AuthorizationRequired(
            "automatic snapshots require explicit authorization".into(),
        )),
        AutomationCapability::Sync
            if authorization.approved_sync_profile_id.is_some() && authorization.push.is_none() =>
        {
            Ok(())
        }
        AutomationCapability::Sync => Err(AutomationError::AuthorizationRequired(
            "automatic sync requires one pre-approved local-only profile and cannot bundle push"
                .into(),
        )),
        AutomationCapability::Push => match &authorization.push {
            Some(push)
                if push.allow_automatic_push
                    && !push.force
                    && !push.remote.trim().is_empty()
                    && !push.branch.trim().is_empty()
                    && !push.identity_id.trim().is_empty() =>
            {
                Ok(())
            }
            _ => Err(AutomationError::AuthorizationRequired(
                "automatic push requires fixed remote, branch and identity; force is forbidden"
                    .into(),
            )),
        },
        _ => Err(AutomationError::AuthorizationRequired(
            "capability is not authorized for automation".into(),
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationRunStatus {
    Queued,
    Running,
    WaitingConfirmation,
    Succeeded,
    Failed,
    Cancelled,
    Skipped,
}

impl AutomationRunStatus {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::WaitingConfirmation
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRun {
    pub id: String,
    pub definition_id: String,
    pub scheduled_for_ms: u64,
    pub triggered_at_ms: u64,
    pub status: AutomationRunStatus,
    pub current_step: Option<String>,
    pub task_ids: Vec<String>,
    pub error_code: Option<String>,
    pub finished_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutomationError {
    InvalidDefinition(String),
    AuthorizationRequired(String),
    NotFound(String),
    Conflict(String),
    Storage(String),
    Capability(String),
}

pub trait AutomationRepository: Send + Sync {
    fn save_definition(&self, definition: &AutomationDefinition) -> Result<(), AutomationError>;
    fn get_definition(&self, id: &str) -> Result<Option<AutomationDefinition>, AutomationError>;
    fn list_definitions(&self) -> Result<Vec<AutomationDefinition>, AutomationError>;
    fn save_run(&self, run: &AutomationRun) -> Result<(), AutomationError>;
    fn list_runs(&self, definition_id: Option<&str>)
        -> Result<Vec<AutomationRun>, AutomationError>;
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryState {
    definitions: BTreeMap<String, AutomationDefinition>,
    runs: BTreeMap<String, AutomationRun>,
}

#[derive(Default)]
pub struct InMemoryAutomationRepository {
    state: Mutex<RepositoryState>,
}

impl AutomationRepository for InMemoryAutomationRepository {
    fn save_definition(&self, definition: &AutomationDefinition) -> Result<(), AutomationError> {
        definition.validate()?;
        self.state
            .lock()
            .expect("automation repository mutex poisoned")
            .definitions
            .insert(definition.id.clone(), definition.clone());
        Ok(())
    }

    fn get_definition(&self, id: &str) -> Result<Option<AutomationDefinition>, AutomationError> {
        Ok(self
            .state
            .lock()
            .expect("automation repository mutex poisoned")
            .definitions
            .get(id)
            .cloned())
    }

    fn list_definitions(&self) -> Result<Vec<AutomationDefinition>, AutomationError> {
        Ok(self
            .state
            .lock()
            .expect("automation repository mutex poisoned")
            .definitions
            .values()
            .cloned()
            .collect())
    }

    fn save_run(&self, run: &AutomationRun) -> Result<(), AutomationError> {
        self.state
            .lock()
            .expect("automation repository mutex poisoned")
            .runs
            .insert(run.id.clone(), run.clone());
        Ok(())
    }

    fn list_runs(
        &self,
        definition_id: Option<&str>,
    ) -> Result<Vec<AutomationRun>, AutomationError> {
        let mut runs = self
            .state
            .lock()
            .expect("automation repository mutex poisoned")
            .runs
            .values()
            .filter(|run| definition_id.is_none_or(|id| run.definition_id == id))
            .cloned()
            .collect::<Vec<_>>();
        runs.sort_by_key(|run| std::cmp::Reverse(run.triggered_at_ms));
        Ok(runs)
    }
}

/// JSON persistence used until the final SQLite migration is registered. Writes
/// use a sibling temporary file and rename, so a crash cannot leave partial JSON.
pub struct FileAutomationRepository {
    path: PathBuf,
    state: Mutex<RepositoryState>,
}

impl FileAutomationRepository {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, AutomationError> {
        let path = path.into();
        let state = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| AutomationError::Storage(error.to_string()))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => RepositoryState::default(),
            Err(error) => return Err(AutomationError::Storage(error.to_string())),
        };
        Ok(Self {
            path,
            state: Mutex::new(state),
        })
    }

    fn persist(&self, state: &RepositoryState) -> Result<(), AutomationError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(storage_error)?;
        }
        let temporary = self.path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(state)
            .map_err(|error| AutomationError::Storage(error.to_string()))?;
        fs::write(&temporary, bytes).map_err(storage_error)?;
        fs::rename(&temporary, &self.path).map_err(storage_error)
    }
}

impl AutomationRepository for FileAutomationRepository {
    fn save_definition(&self, definition: &AutomationDefinition) -> Result<(), AutomationError> {
        definition.validate()?;
        let mut state = self.state.lock().expect("automation file mutex poisoned");
        state
            .definitions
            .insert(definition.id.clone(), definition.clone());
        self.persist(&state)
    }

    fn get_definition(&self, id: &str) -> Result<Option<AutomationDefinition>, AutomationError> {
        Ok(self
            .state
            .lock()
            .expect("automation file mutex poisoned")
            .definitions
            .get(id)
            .cloned())
    }

    fn list_definitions(&self) -> Result<Vec<AutomationDefinition>, AutomationError> {
        Ok(self
            .state
            .lock()
            .expect("automation file mutex poisoned")
            .definitions
            .values()
            .cloned()
            .collect())
    }

    fn save_run(&self, run: &AutomationRun) -> Result<(), AutomationError> {
        let mut state = self.state.lock().expect("automation file mutex poisoned");
        state.runs.insert(run.id.clone(), run.clone());
        self.persist(&state)
    }

    fn list_runs(
        &self,
        definition_id: Option<&str>,
    ) -> Result<Vec<AutomationRun>, AutomationError> {
        let mut runs = self
            .state
            .lock()
            .expect("automation file mutex poisoned")
            .runs
            .values()
            .filter(|run| definition_id.is_none_or(|id| run.definition_id == id))
            .cloned()
            .collect::<Vec<_>>();
        runs.sort_by_key(|run| std::cmp::Reverse(run.triggered_at_ms));
        Ok(runs)
    }
}

fn storage_error(error: io::Error) -> AutomationError {
    AutomationError::Storage(error.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueRun {
    pub definition_id: String,
    pub scheduled_for_ms: u64,
}

/// Stateful scheduler core. `poll` persists every claimed occurrence before it
/// is returned, providing duplicate-trigger protection across repeated ticks.
pub struct AutomationScheduler<R> {
    repository: Arc<R>,
    running_by_definition: Mutex<BTreeMap<String, u32>>,
    locked_resources: Mutex<BTreeSet<String>>,
}

impl<R: AutomationRepository> AutomationScheduler<R> {
    pub fn new(repository: Arc<R>) -> Self {
        Self {
            repository,
            running_by_definition: Mutex::new(BTreeMap::new()),
            locked_resources: Mutex::new(BTreeSet::new()),
        }
    }

    pub fn poll(&self, now_ms: u64) -> Result<Vec<DueRun>, AutomationError> {
        self.poll_with_resume_policy(now_ms, false)
    }

    /// Poll used after application startup or machine resume. Unlike a normal
    /// tick it applies the configured missed-run policy explicitly.
    pub fn poll_after_resume(&self, now_ms: u64) -> Result<Vec<DueRun>, AutomationError> {
        self.poll_with_resume_policy(now_ms, true)
    }

    fn poll_with_resume_policy(
        &self,
        now_ms: u64,
        resumed: bool,
    ) -> Result<Vec<DueRun>, AutomationError> {
        let mut due = Vec::new();
        for mut definition in self.repository.list_definitions()? {
            if !definition.enabled
                || definition
                    .backoff_until_ms
                    .is_some_and(|backoff| now_ms < backoff)
            {
                continue;
            }
            definition.validate()?;
            let active = self
                .running_by_definition
                .lock()
                .expect("automation running mutex poisoned")
                .get(&definition.id)
                .copied()
                .unwrap_or(0);
            if active >= definition.max_concurrent_runs {
                continue;
            }
            let occurrences = due_occurrences(&definition, now_ms, resumed)?;
            for scheduled_for_ms in occurrences
                .into_iter()
                .take((definition.max_concurrent_runs - active) as usize)
            {
                // A persisted run with the same definition/time is the durable
                // idempotency key used after resume or application restart.
                let duplicate =
                    self.repository
                        .list_runs(Some(&definition.id))?
                        .iter()
                        .any(|run| {
                            run.scheduled_for_ms == scheduled_for_ms
                                && run.status != AutomationRunStatus::Skipped
                        });
                if !duplicate {
                    due.push(DueRun {
                        definition_id: definition.id.clone(),
                        scheduled_for_ms,
                    });
                }
            }
            definition.last_scheduled_at_ms = Some(now_ms);
            definition.next_run_at_ms = next_after(
                &definition.schedule,
                definition.timezone_offset_minutes,
                now_ms,
            )?;
            definition.updated_at_ms = now_ms;
            self.repository.save_definition(&definition)?;
        }
        Ok(due)
    }

    pub fn set_enabled(
        &self,
        definition_id: &str,
        enabled: bool,
        now_ms: u64,
    ) -> Result<AutomationDefinition, AutomationError> {
        let mut definition = self
            .repository
            .get_definition(definition_id)?
            .ok_or_else(|| AutomationError::NotFound(definition_id.to_owned()))?;
        definition.enabled = enabled;
        definition.updated_at_ms = now_ms;
        if enabled {
            definition.validate()?;
            definition.next_run_at_ms = next_after(
                &definition.schedule,
                definition.timezone_offset_minutes,
                now_ms,
            )?;
        }
        self.repository.save_definition(&definition)?;
        Ok(definition)
    }

    pub fn cancel_run(
        &self,
        run: &mut AutomationRun,
        definition: &AutomationDefinition,
        now_ms: u64,
    ) -> Result<(), AutomationError> {
        if !run.status.is_active() {
            return Err(AutomationError::Conflict(
                "only active automation runs can be cancelled".into(),
            ));
        }
        for step in &definition.steps {
            self.locked_resources
                .lock()
                .expect("automation resource mutex poisoned")
                .remove(&step.resource_key);
        }
        if let Some(active) = self
            .running_by_definition
            .lock()
            .expect("automation running mutex poisoned")
            .get_mut(&definition.id)
        {
            *active = active.saturating_sub(1);
        }
        run.status = AutomationRunStatus::Cancelled;
        run.error_code = Some("AUTOMATION_CANCELLED".into());
        run.finished_at_ms = Some(now_ms);
        self.repository.save_run(run)
    }

    pub fn try_start(
        &self,
        run: &mut AutomationRun,
        definition: &AutomationDefinition,
    ) -> Result<bool, AutomationError> {
        definition.validate()?;
        let resources = definition
            .steps
            .iter()
            .map(|step| step.resource_key.clone())
            .collect::<BTreeSet<_>>();
        let mut locked = self
            .locked_resources
            .lock()
            .expect("automation resource mutex poisoned");
        if resources.iter().any(|resource| locked.contains(resource)) {
            return Ok(false);
        }
        let mut running = self
            .running_by_definition
            .lock()
            .expect("automation running mutex poisoned");
        let active = running.get(&definition.id).copied().unwrap_or(0);
        if active >= definition.max_concurrent_runs {
            return Ok(false);
        }
        locked.extend(resources);
        running.insert(definition.id.clone(), active + 1);
        run.status = AutomationRunStatus::Running;
        self.repository.save_run(run)?;
        Ok(true)
    }

    pub fn finish(
        &self,
        run: &mut AutomationRun,
        definition: &mut AutomationDefinition,
        succeeded: bool,
        now_ms: u64,
    ) -> Result<(), AutomationError> {
        for step in &definition.steps {
            self.locked_resources
                .lock()
                .expect("automation resource mutex poisoned")
                .remove(&step.resource_key);
        }
        let mut running = self
            .running_by_definition
            .lock()
            .expect("automation running mutex poisoned");
        if let Some(active) = running.get_mut(&definition.id) {
            *active = active.saturating_sub(1);
        }
        run.status = if succeeded {
            AutomationRunStatus::Succeeded
        } else {
            AutomationRunStatus::Failed
        };
        run.finished_at_ms = Some(now_ms);
        if succeeded {
            definition.consecutive_failures = 0;
            definition.backoff_until_ms = None;
        } else {
            definition.consecutive_failures = definition.consecutive_failures.saturating_add(1);
            let exponent = definition.consecutive_failures.saturating_sub(1).min(8);
            let delay_ms = 30_000_u64.saturating_mul(1_u64 << exponent);
            definition.backoff_until_ms = Some(now_ms.saturating_add(delay_ms));
            if definition.consecutive_failures >= definition.disable_after_failures {
                definition.enabled = false;
            }
        }
        definition.updated_at_ms = now_ms;
        self.repository.save_run(run)?;
        self.repository.save_definition(definition)
    }

    /// Active runs cannot resume an in-process capability after restart. They
    /// are failed audibly; waiting confirmations remain stopped and never apply.
    pub fn recover_after_restart(&self, now_ms: u64) -> Result<usize, AutomationError> {
        let mut recovered = 0;
        for mut run in self.repository.list_runs(None)? {
            if run.status.is_active() {
                run.status = AutomationRunStatus::Failed;
                run.error_code = Some("AUTOMATION_INTERRUPTED".into());
                run.finished_at_ms = Some(now_ms);
                self.repository.save_run(&run)?;
                recovered += 1;
            }
        }
        Ok(recovered)
    }
}

fn due_occurrences(
    definition: &AutomationDefinition,
    now_ms: u64,
    resumed: bool,
) -> Result<Vec<u64>, AutomationError> {
    if now_ms < definition.next_run_at_ms {
        return Ok(Vec::new());
    }
    if !resumed {
        return Ok(vec![definition.next_run_at_ms]);
    }
    match definition.missed_run_policy {
        MissedRunPolicy::Skip => Ok(Vec::new()),
        MissedRunPolicy::RunOnce => Ok(vec![now_ms]),
        MissedRunPolicy::CatchUp => {
            let mut occurrences = Vec::new();
            let mut cursor = definition.next_run_at_ms;
            while cursor <= now_ms && occurrences.len() < definition.max_catch_up_runs as usize {
                occurrences.push(cursor);
                let next = next_after(
                    &definition.schedule,
                    definition.timezone_offset_minutes,
                    cursor,
                )?;
                if next <= cursor {
                    return Err(AutomationError::InvalidDefinition(
                        "schedule did not advance".into(),
                    ));
                }
                cursor = next;
            }
            Ok(occurrences)
        }
    }
}

fn validate_schedule(schedule: &ScheduleSpec) -> Result<(), AutomationError> {
    match schedule {
        ScheduleSpec::Interval { every_seconds } if *every_seconds > 0 => Ok(()),
        ScheduleSpec::Interval { .. } => Err(AutomationError::InvalidDefinition(
            "interval must be greater than zero".into(),
        )),
        ScheduleSpec::Daily {
            hour,
            minute,
            weekdays,
        } if *hour < 24 && *minute < 60 && weekdays.iter().all(|day| (1..=7).contains(day)) => {
            Ok(())
        }
        ScheduleSpec::Daily { .. } => Err(AutomationError::InvalidDefinition(
            "daily schedule contains an invalid time or weekday".into(),
        )),
    }
}

fn next_after(
    schedule: &ScheduleSpec,
    timezone_offset_minutes: i16,
    after_ms: u64,
) -> Result<u64, AutomationError> {
    validate_schedule(schedule)?;
    match schedule {
        ScheduleSpec::Interval { every_seconds } => {
            Ok(after_ms.saturating_add(every_seconds.saturating_mul(1_000)))
        }
        ScheduleSpec::Daily {
            hour,
            minute,
            weekdays,
        } => {
            let offset_ms = i64::from(timezone_offset_minutes) * 60_000;
            let local_ms = (after_ms as i128 + offset_ms as i128).max(0) as u64;
            let current_day = local_ms / 86_400_000;
            let selected = weekdays.iter().copied().collect::<BTreeSet<_>>();
            for day_offset in 0..=7_u64 {
                let day = current_day + day_offset;
                // 1970-01-01 was Thursday (ISO weekday 4).
                let weekday = ((day + 3) % 7 + 1) as u8;
                if !selected.is_empty() && !selected.contains(&weekday) {
                    continue;
                }
                let candidate_local =
                    day * 86_400_000 + u64::from(*hour) * 3_600_000 + u64::from(*minute) * 60_000;
                let candidate_utc = candidate_local as i128 - offset_ms as i128;
                if candidate_utc > after_ms as i128 {
                    return Ok(candidate_utc as u64);
                }
            }
            Err(AutomationError::InvalidDefinition(
                "daily schedule has no next occurrence".into(),
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapabilityOutcome {
    Succeeded { task_id: String },
    Failed { task_id: String, error_code: String },
    Sensitive { task_id: String },
    Conflict { task_id: String },
}

/// Adapter boundary to TaskWorker/domain services. Implementations must create
/// one independent Task for each invocation and return its id.
pub trait CapabilityRunner: Send + Sync {
    fn run(
        &self,
        capability: AutomationCapability,
        definition: &AutomationDefinition,
        step: &WorkflowStepDefinition,
    ) -> Result<CapabilityOutcome, AutomationError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowResult {
    Succeeded,
    Failed(String),
    WaitingConfirmation(String),
}

pub struct WorkflowExecutor<C> {
    runner: C,
    registered: BTreeSet<AutomationCapability>,
}

impl<C: CapabilityRunner> WorkflowExecutor<C> {
    pub fn new(runner: C, registered: impl IntoIterator<Item = AutomationCapability>) -> Self {
        Self {
            runner,
            registered: registered.into_iter().collect(),
        }
    }

    pub fn execute(
        &self,
        definition: &AutomationDefinition,
        run: &mut AutomationRun,
    ) -> Result<WorkflowResult, AutomationError> {
        definition.validate()?;
        for step in &definition.steps {
            if !self.registered.contains(&step.capability) {
                return Err(AutomationError::Capability(format!(
                    "capability {:?} is not registered",
                    step.capability
                )));
            }
            // Revalidate immediately before invocation to prevent a stale or
            // tampered persisted authorization from bypassing current policy.
            validate_capability(step.capability, &definition.authorization)?;
            run.current_step = Some(step.id.clone());
            match self.runner.run(step.capability, definition, step)? {
                CapabilityOutcome::Succeeded { task_id } => run.task_ids.push(task_id),
                CapabilityOutcome::Sensitive { task_id }
                | CapabilityOutcome::Conflict { task_id } => {
                    run.task_ids.push(task_id);
                    run.status = AutomationRunStatus::WaitingConfirmation;
                    return Ok(WorkflowResult::WaitingConfirmation(step.id.clone()));
                }
                CapabilityOutcome::Failed {
                    task_id,
                    error_code,
                } => {
                    run.task_ids.push(task_id);
                    if step.failure_policy == WorkflowFailurePolicy::Stop {
                        return Ok(WorkflowResult::Failed(error_code));
                    }
                }
            }
        }
        Ok(WorkflowResult::Succeeded)
    }
}

pub fn automation_store_path(vibe_home: &Path) -> PathBuf {
    vibe_home.join("automation").join("schedules.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    fn read_only_definition(now: u64) -> AutomationDefinition {
        let mut definition = AutomationDefinition::disabled(
            "daily-check",
            "Daily check",
            ScheduleSpec::Interval { every_seconds: 60 },
            vec![WorkflowStepDefinition {
                id: "status".into(),
                capability: AutomationCapability::Status,
                resource_key: "project:p1".into(),
                failure_policy: WorkflowFailurePolicy::Stop,
            }],
            now,
        )
        .unwrap();
        definition.enabled = true;
        definition
    }

    #[test]
    fn automation_is_disabled_by_default_and_write_steps_require_authorization() {
        let definition = AutomationDefinition::disabled(
            "snapshot",
            "Snapshot",
            ScheduleSpec::Interval { every_seconds: 60 },
            vec![WorkflowStepDefinition {
                id: "snapshot".into(),
                capability: AutomationCapability::Snapshot,
                resource_key: "project:p1".into(),
                failure_policy: WorkflowFailurePolicy::Stop,
            }],
            0,
        );
        assert!(matches!(
            definition,
            Err(AutomationError::AuthorizationRequired(_))
        ));
        let disabled = AutomationDefinition::disabled(
            "scan",
            "Scan",
            ScheduleSpec::Interval { every_seconds: 60 },
            vec![WorkflowStepDefinition {
                id: "scan".into(),
                capability: AutomationCapability::Scan,
                resource_key: "root:r1".into(),
                failure_policy: WorkflowFailurePolicy::Stop,
            }],
            0,
        )
        .unwrap();
        assert!(!disabled.enabled);
    }

    #[test]
    fn push_is_bound_and_force_is_always_rejected() {
        let mut definition = read_only_definition(0);
        definition.steps[0].capability = AutomationCapability::Push;
        definition.authorization.push = Some(PushAuthorization {
            remote: "origin".into(),
            branch: "main".into(),
            identity_id: "identity-1".into(),
            allow_automatic_push: true,
            force: true,
        });
        assert!(matches!(
            definition.validate(),
            Err(AutomationError::AuthorizationRequired(_))
        ));
        definition.authorization.push.as_mut().unwrap().force = false;
        assert!(definition.validate().is_ok());
    }

    #[test]
    fn sleep_resume_catches_up_with_a_bounded_number_of_runs_and_deduplicates() {
        let repository = Arc::new(InMemoryAutomationRepository::default());
        let mut definition = read_only_definition(0);
        definition.missed_run_policy = MissedRunPolicy::CatchUp;
        definition.max_catch_up_runs = 2;
        definition.max_concurrent_runs = 2;
        repository.save_definition(&definition).unwrap();
        let scheduler = AutomationScheduler::new(repository.clone());
        let due = scheduler.poll_after_resume(5 * 60_000).unwrap();
        assert_eq!(due.len(), 2);
        for (index, occurrence) in due.iter().enumerate() {
            repository
                .save_run(&AutomationRun {
                    id: format!("run-{index}"),
                    definition_id: occurrence.definition_id.clone(),
                    scheduled_for_ms: occurrence.scheduled_for_ms,
                    triggered_at_ms: 5 * 60_000,
                    status: AutomationRunStatus::Queued,
                    current_step: None,
                    task_ids: Vec::new(),
                    error_code: None,
                    finished_at_ms: None,
                })
                .unwrap();
        }
        assert!(scheduler.poll_after_resume(5 * 60_000).unwrap().is_empty());
    }

    #[test]
    fn resume_skip_policy_does_not_compensate_missed_work() {
        let repository = Arc::new(InMemoryAutomationRepository::default());
        let mut definition = read_only_definition(0);
        definition.missed_run_policy = MissedRunPolicy::Skip;
        repository.save_definition(&definition).unwrap();
        let scheduler = AutomationScheduler::new(repository);
        assert!(scheduler.poll_after_resume(10 * 60_000).unwrap().is_empty());
    }

    #[test]
    fn resource_lock_prevents_overlapping_workflows() {
        let repository = Arc::new(InMemoryAutomationRepository::default());
        let definition = read_only_definition(0);
        repository.save_definition(&definition).unwrap();
        let scheduler = AutomationScheduler::new(repository);
        let mut first = run("run-1");
        let mut second = run("run-2");
        assert!(scheduler.try_start(&mut first, &definition).unwrap());
        assert!(!scheduler.try_start(&mut second, &definition).unwrap());
    }

    #[test]
    fn pause_and_cancel_are_persisted_and_release_resource_lock() {
        let repository = Arc::new(InMemoryAutomationRepository::default());
        let definition = read_only_definition(0);
        repository.save_definition(&definition).unwrap();
        let scheduler = AutomationScheduler::new(repository.clone());
        let paused = scheduler.set_enabled(&definition.id, false, 10).unwrap();
        assert!(!paused.enabled);

        let mut enabled = paused.clone();
        enabled.enabled = true;
        repository.save_definition(&enabled).unwrap();
        let mut first = run("cancel-me");
        assert!(scheduler.try_start(&mut first, &enabled).unwrap());
        scheduler.cancel_run(&mut first, &enabled, 20).unwrap();
        assert_eq!(first.status, AutomationRunStatus::Cancelled);
        let mut second = run("after-cancel");
        assert!(scheduler.try_start(&mut second, &enabled).unwrap());
    }

    #[test]
    fn failure_backoff_eventually_disables_definition() {
        let repository = Arc::new(InMemoryAutomationRepository::default());
        let mut definition = read_only_definition(0);
        definition.disable_after_failures = 2;
        repository.save_definition(&definition).unwrap();
        let scheduler = AutomationScheduler::new(repository);
        for index in 0..2 {
            let mut current = run(&format!("run-{index}"));
            assert!(scheduler.try_start(&mut current, &definition).unwrap());
            scheduler
                .finish(&mut current, &mut definition, false, index * 60_000)
                .unwrap();
        }
        assert!(!definition.enabled);
        assert_eq!(definition.consecutive_failures, 2);
    }

    #[test]
    fn restart_fails_active_and_waiting_runs_without_resuming_writes() {
        let repository = Arc::new(InMemoryAutomationRepository::default());
        for (id, status) in [
            ("running", AutomationRunStatus::Running),
            ("waiting", AutomationRunStatus::WaitingConfirmation),
            ("done", AutomationRunStatus::Succeeded),
        ] {
            let mut item = run(id);
            item.status = status;
            repository.save_run(&item).unwrap();
        }
        let scheduler = AutomationScheduler::new(repository.clone());
        assert_eq!(scheduler.recover_after_restart(99).unwrap(), 2);
        let runs = repository.list_runs(None).unwrap();
        assert_eq!(
            runs.iter()
                .filter(|item| item.error_code.as_deref() == Some("AUTOMATION_INTERRUPTED"))
                .count(),
            2
        );
    }

    struct Runner {
        calls: AtomicUsize,
        stop_at: Option<AutomationCapability>,
    }

    impl CapabilityRunner for Runner {
        fn run(
            &self,
            capability: AutomationCapability,
            _definition: &AutomationDefinition,
            _step: &WorkflowStepDefinition,
        ) -> Result<CapabilityOutcome, AutomationError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if self.stop_at == Some(capability) {
                return Ok(CapabilityOutcome::Sensitive {
                    task_id: format!("task-{call}"),
                });
            }
            Ok(CapabilityOutcome::Succeeded {
                task_id: format!("task-{call}"),
            })
        }
    }

    #[test]
    fn controlled_workflow_stops_on_sensitive_diff_before_sync() {
        let mut definition = read_only_definition(0);
        definition.authorization.allow_snapshot = true;
        definition.authorization.approved_sync_profile_id = Some("profile-1".into());
        definition.steps = vec![
            step("scan", AutomationCapability::Scan),
            step("snapshot", AutomationCapability::Snapshot),
            step("diff", AutomationCapability::Diff),
            step("sync", AutomationCapability::Sync),
            step("git-status", AutomationCapability::GitStatus),
        ];
        definition.validate().unwrap();
        let executor = WorkflowExecutor::new(
            Runner {
                calls: AtomicUsize::new(0),
                stop_at: Some(AutomationCapability::Diff),
            },
            [
                AutomationCapability::Scan,
                AutomationCapability::Snapshot,
                AutomationCapability::Diff,
                AutomationCapability::Sync,
                AutomationCapability::GitStatus,
            ],
        );
        let mut current = run("workflow");
        assert_eq!(
            executor.execute(&definition, &mut current).unwrap(),
            WorkflowResult::WaitingConfirmation("diff".into())
        );
        assert_eq!(current.task_ids.len(), 3);
        assert_eq!(current.status, AutomationRunStatus::WaitingConfirmation);
    }

    #[test]
    fn file_repository_survives_restart() {
        let temp = TempDir::new().unwrap();
        let path = automation_store_path(temp.path());
        {
            let repository = FileAutomationRepository::open(&path).unwrap();
            repository
                .save_definition(&read_only_definition(0))
                .unwrap();
            repository.save_run(&run("persisted")).unwrap();
        }
        let reopened = FileAutomationRepository::open(&path).unwrap();
        assert_eq!(reopened.list_definitions().unwrap().len(), 1);
        assert_eq!(reopened.list_runs(None).unwrap().len(), 1);
    }

    #[test]
    fn fixed_timezone_daily_schedule_handles_day_boundary() {
        // UTC day 0 at 23:30, timezone UTC+8 => local day 1 at 07:30.
        let after = 23 * 3_600_000 + 30 * 60_000;
        let next = next_after(
            &ScheduleSpec::Daily {
                hour: 8,
                minute: 0,
                weekdays: Vec::new(),
            },
            480,
            after,
        )
        .unwrap();
        assert_eq!(next - after, 30 * 60_000);
    }

    fn step(id: &str, capability: AutomationCapability) -> WorkflowStepDefinition {
        WorkflowStepDefinition {
            id: id.into(),
            capability,
            resource_key: "project:p1".into(),
            failure_policy: WorkflowFailurePolicy::Stop,
        }
    }

    fn run(id: &str) -> AutomationRun {
        AutomationRun {
            id: id.into(),
            definition_id: "daily-check".into(),
            scheduled_for_ms: 60_000,
            triggered_at_ms: 60_000,
            status: AutomationRunStatus::Queued,
            current_step: None,
            task_ids: Vec::new(),
            error_code: None,
            finished_at_ms: None,
        }
    }
}
