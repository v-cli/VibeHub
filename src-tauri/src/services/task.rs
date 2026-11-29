//! Shared lifecycle for background operations.
//!
//! Persistence is injected through [`TaskRepository`]. Implementations must make
//! `replace` atomic (SQLite implementations should use a transaction and a
//! revision predicate) so a task terminal state and its audit result agree.

use crate::error::{ApiError, ErrorCode};
use crate::events::{EventBus, TaskEvent, TaskEventType};
use crate::security::redact::{redact, redact_command};
use crate::services::process_runner::CancellationToken;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::PathBuf;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const ERROR_TASK_INTERRUPTED: &str = "TASK_INTERRUPTED";
pub const ERROR_TASK_CANCELLED: &str = "PROCESS_CANCELLED";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Running,
    WaitingConfirmation,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Queued, Self::Running | Self::Cancelled)
                | (
                    Self::Running,
                    Self::WaitingConfirmation | Self::Succeeded | Self::Failed | Self::Cancelled
                )
                | (
                    Self::WaitingConfirmation,
                    Self::Running | Self::Cancelled | Self::Failed
                )
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum TaskProgress {
    Indeterminate,
    Percent(u8),
}

impl TaskProgress {
    pub fn percent(value: u8) -> Result<Self, TaskServiceError> {
        if value <= 100 {
            Ok(Self::Percent(value))
        } else {
            Err(TaskServiceError::InvalidProgress(value as u16))
        }
    }

    pub fn as_percent(self) -> Option<u8> {
        match self {
            Self::Indeterminate => None,
            Self::Percent(value) => Some(value),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationClass {
    ReadOnly,
    Write,
    Remote,
    Destructive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord {
    pub id: String,
    pub request_id: String,
    pub operation_type: String,
    pub project_reference: Option<String>,
    pub status: TaskStatus,
    pub risk_level: RiskLevel,
    pub operation_class: OperationClass,
    pub progress: TaskProgress,
    pub command_preview: String,
    pub parent_task_id: Option<String>,
    pub retry_of_task_id: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: String,
    pub task_id: String,
    pub request_id: String,
    pub actor: String,
    pub local_session_id: String,
    pub operation_type: String,
    pub project_reference: Option<String>,
    pub risk_level: RiskLevel,
    pub operation_class: OperationClass,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub result: Option<TaskStatus>,
    pub error_code: Option<String>,
    pub command_preview: String,
}

#[derive(Debug, Clone)]
pub struct CreateTask {
    pub operation_type: String,
    pub project_reference: Option<String>,
    pub risk_level: RiskLevel,
    pub operation_class: OperationClass,
    pub actor: String,
    pub local_session_id: String,
    pub executable: PathBuf,
    pub args: Vec<OsString>,
    pub parent_task_id: Option<String>,
    pub retry_of_task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepositoryError {
    NotFound,
    Conflict,
    Storage(String),
}

/// Repository boundary owned by Task Service. A SQLite adapter can implement
/// this trait without exposing database details to lifecycle code.
pub trait TaskRepository: Send + Sync {
    fn create(&self, task: TaskRecord, audit: AuditEntry) -> Result<(), RepositoryError>;
    fn get(&self, task_id: &str) -> Result<Option<TaskRecord>, RepositoryError>;
    fn list(&self) -> Result<Vec<TaskRecord>, RepositoryError>;
    fn get_audit(&self, task_id: &str) -> Result<Option<AuditEntry>, RepositoryError>;
    /// Atomically stores the new task revision and matching audit state.
    fn replace(
        &self,
        expected_revision: u64,
        task: TaskRecord,
        audit: AuditEntry,
    ) -> Result<(), RepositoryError>;
}

#[derive(Default)]
pub struct InMemoryTaskRepository {
    state: Mutex<MemoryState>,
}

#[derive(Default)]
struct MemoryState {
    tasks: BTreeMap<String, TaskRecord>,
    audits: BTreeMap<String, AuditEntry>,
}

impl TaskRepository for InMemoryTaskRepository {
    fn create(&self, task: TaskRecord, audit: AuditEntry) -> Result<(), RepositoryError> {
        let mut state = self.state.lock().expect("task repository mutex poisoned");
        if state.tasks.contains_key(&task.id) {
            return Err(RepositoryError::Conflict);
        }
        state.audits.insert(task.id.clone(), audit);
        state.tasks.insert(task.id.clone(), task);
        Ok(())
    }

    fn get(&self, task_id: &str) -> Result<Option<TaskRecord>, RepositoryError> {
        Ok(self
            .state
            .lock()
            .expect("task repository mutex poisoned")
            .tasks
            .get(task_id)
            .cloned())
    }

    fn list(&self) -> Result<Vec<TaskRecord>, RepositoryError> {
        let mut tasks = self
            .state
            .lock()
            .expect("task repository mutex poisoned")
            .tasks
            .values()
            .cloned()
            .collect::<Vec<_>>();
        tasks.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        Ok(tasks)
    }

    fn get_audit(&self, task_id: &str) -> Result<Option<AuditEntry>, RepositoryError> {
        Ok(self
            .state
            .lock()
            .expect("task repository mutex poisoned")
            .audits
            .get(task_id)
            .cloned())
    }

    fn replace(
        &self,
        expected_revision: u64,
        task: TaskRecord,
        audit: AuditEntry,
    ) -> Result<(), RepositoryError> {
        let mut state = self.state.lock().expect("task repository mutex poisoned");
        let current = state.tasks.get(&task.id).ok_or(RepositoryError::NotFound)?;
        if current.revision != expected_revision || task.revision != expected_revision + 1 {
            return Err(RepositoryError::Conflict);
        }
        state.audits.insert(task.id.clone(), audit);
        state.tasks.insert(task.id.clone(), task);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskServiceError {
    NotFound(String),
    InvalidTransition { from: TaskStatus, to: TaskStatus },
    InvalidProgress(u16),
    Repository(String),
    ConcurrentUpdate,
}

impl TaskServiceError {
    pub fn to_api_error(&self) -> ApiError {
        let (code, message, retryable) = match self {
            Self::NotFound(_) => (ErrorCode::NotFound, "Task was not found".to_owned(), false),
            Self::InvalidTransition { from, to } => (
                ErrorCode::InvalidArgument,
                format!("Illegal task transition from {from:?} to {to:?}"),
                false,
            ),
            Self::InvalidProgress(value) => (
                ErrorCode::InvalidArgument,
                format!("Task progress must be between 0 and 100, got {value}"),
                false,
            ),
            Self::Repository(_) => (
                ErrorCode::DatabaseError,
                "Task persistence failed".to_owned(),
                true,
            ),
            Self::ConcurrentUpdate => (
                ErrorCode::DatabaseError,
                "Task was updated concurrently".to_owned(),
                true,
            ),
        };
        ApiError {
            code,
            message,
            retryable,
            details: None,
        }
    }
}

pub trait Clock: Send + Sync {
    fn now(&self) -> String;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> String {
        format_rfc3339(SystemTime::now())
    }
}

pub trait IdGenerator: Send + Sync {
    fn next_id(&self) -> String;
}

#[derive(Default)]
pub struct UuidGenerator;

impl IdGenerator for UuidGenerator {
    fn next_id(&self) -> String {
        Uuid::new_v4().to_string()
    }
}

pub struct TaskService {
    repository: Arc<dyn TaskRepository>,
    events: EventBus,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    cancellations: Mutex<HashMap<String, Arc<CancellationToken>>>,
}

impl TaskService {
    pub fn new(repository: Arc<dyn TaskRepository>, events: EventBus) -> Self {
        Self::with_dependencies(
            repository,
            events,
            Arc::new(SystemClock),
            Arc::new(UuidGenerator),
        )
    }

    pub fn with_dependencies(
        repository: Arc<dyn TaskRepository>,
        events: EventBus,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
    ) -> Self {
        Self {
            repository,
            events,
            clock,
            ids,
            cancellations: Mutex::new(HashMap::new()),
        }
    }

    pub fn create(&self, input: CreateTask) -> Result<TaskRecord, TaskServiceError> {
        let task_id = self.ids.next_id();
        let request_id = self.ids.next_id();
        let audit_id = self.ids.next_id();
        let now = self.clock.now();
        let command_preview = redact_command(&input.executable, &input.args);
        let operation_type = redact(&input.operation_type);
        let project_reference = input.project_reference.as_deref().map(redact);
        let actor = redact(&input.actor);
        let local_session_id = redact(&input.local_session_id);
        let task = TaskRecord {
            id: task_id.clone(),
            request_id: request_id.clone(),
            operation_type: operation_type.clone(),
            project_reference: project_reference.clone(),
            status: TaskStatus::Queued,
            risk_level: input.risk_level,
            operation_class: input.operation_class,
            progress: TaskProgress::Indeterminate,
            command_preview: command_preview.clone(),
            parent_task_id: input.parent_task_id,
            retry_of_task_id: input.retry_of_task_id,
            created_at: now.clone(),
            started_at: None,
            finished_at: None,
            error_code: None,
            revision: 0,
        };
        let audit = AuditEntry {
            id: audit_id,
            task_id: task_id.clone(),
            request_id,
            actor,
            local_session_id,
            operation_type,
            project_reference,
            risk_level: input.risk_level,
            operation_class: input.operation_class,
            started_at: now,
            finished_at: None,
            result: None,
            error_code: None,
            command_preview,
        };
        self.repository
            .create(task.clone(), audit)
            .map_err(map_repository_error)?;
        self.cancellations
            .lock()
            .expect("cancellation registry mutex poisoned")
            .insert(task_id, Arc::new(CancellationToken::default()));
        Ok(task)
    }

    pub fn get(&self, task_id: &str) -> Result<TaskRecord, TaskServiceError> {
        self.repository
            .get(task_id)
            .map_err(map_repository_error)?
            .ok_or_else(|| TaskServiceError::NotFound(task_id.to_owned()))
    }

    pub fn list(&self) -> Result<Vec<TaskRecord>, TaskServiceError> {
        self.repository.list().map_err(map_repository_error)
    }

    /// Creates a new queued task linked to immutable history. The original is
    /// never reset or overwritten, and only terminal tasks may be retried.
    pub fn retry(
        &self,
        original_task_id: &str,
        mut input: CreateTask,
    ) -> Result<TaskRecord, TaskServiceError> {
        let original = self.get(original_task_id)?;
        if !original.status.is_terminal() {
            return Err(TaskServiceError::InvalidTransition {
                from: original.status,
                to: TaskStatus::Queued,
            });
        }
        input.retry_of_task_id = Some(original.id);
        self.create(input)
    }

    pub fn cancellation_token(
        &self,
        task_id: &str,
    ) -> Result<Arc<CancellationToken>, TaskServiceError> {
        if let Some(token) = self
            .cancellations
            .lock()
            .expect("cancellation registry mutex poisoned")
            .get(task_id)
            .cloned()
        {
            return Ok(token);
        }
        let task = self.get(task_id)?;
        if task.status.is_terminal() {
            return Err(TaskServiceError::InvalidTransition {
                from: task.status,
                to: TaskStatus::Cancelled,
            });
        }
        let token = Arc::new(CancellationToken::default());
        self.cancellations
            .lock()
            .expect("cancellation registry mutex poisoned")
            .insert(task_id.to_owned(), token.clone());
        Ok(token)
    }

    pub fn start(&self, task_id: &str) -> Result<TaskRecord, TaskServiceError> {
        self.transition(
            task_id,
            TaskStatus::Running,
            None,
            None,
            TaskEventType::Started,
        )
    }

    pub fn wait_for_confirmation(
        &self,
        task_id: &str,
        message: impl AsRef<str>,
    ) -> Result<TaskRecord, TaskServiceError> {
        self.transition(
            task_id,
            TaskStatus::WaitingConfirmation,
            None,
            Some(redact(message.as_ref())),
            TaskEventType::WaitingConfirmation,
        )
    }

    pub fn resume(&self, task_id: &str) -> Result<TaskRecord, TaskServiceError> {
        self.transition(
            task_id,
            TaskStatus::Running,
            None,
            None,
            TaskEventType::Started,
        )
    }

    pub fn update_progress(
        &self,
        task_id: &str,
        progress: TaskProgress,
        message: Option<&str>,
    ) -> Result<TaskRecord, TaskServiceError> {
        if let TaskProgress::Percent(value) = progress {
            if value > 100 {
                return Err(TaskServiceError::InvalidProgress(value as u16));
            }
        }
        for _ in 0..16 {
            let current = self.get(task_id)?;
            if current.status != TaskStatus::Running {
                return Err(TaskServiceError::InvalidTransition {
                    from: current.status,
                    to: TaskStatus::Running,
                });
            }
            let mut next = current.clone();
            next.progress = progress;
            next.revision += 1;
            let audit = self.audit_for(&next)?;
            match self
                .repository
                .replace(current.revision, next.clone(), audit)
            {
                Ok(()) => {
                    let mut event = self.event_for(&next, TaskEventType::Progress);
                    event.progress = progress.as_percent();
                    event.message = message.map(redact);
                    self.events.publish(event);
                    return Ok(next);
                }
                Err(RepositoryError::Conflict) => continue,
                Err(error) => return Err(map_repository_error(error)),
            }
        }
        Err(TaskServiceError::ConcurrentUpdate)
    }

    /// Publishes a non-fatal warning without changing task state. The warning
    /// is delivered through the non-lossy event path.
    pub fn publish_warning(
        &self,
        task_id: &str,
        warning_code: impl Into<String>,
        message: impl AsRef<str>,
    ) -> Result<(), TaskServiceError> {
        let task = self.get(task_id)?;
        if task.status.is_terminal() {
            return Err(TaskServiceError::InvalidTransition {
                from: task.status,
                to: task.status,
            });
        }
        let mut event = self.event_for(&task, TaskEventType::Warning);
        let warning_code: String = warning_code.into();
        event.warning_code = Some(redact(&warning_code));
        event.message = Some(redact(message.as_ref()));
        self.events.publish(event);
        Ok(())
    }

    /// Publishes a redacted diagnostic line. Log events are intentionally
    /// lossy under backpressure and are never persisted as raw stdout/stderr.
    pub fn publish_log(
        &self,
        task_id: &str,
        message: impl AsRef<str>,
    ) -> Result<(), TaskServiceError> {
        let task = self.get(task_id)?;
        if task.status.is_terminal() {
            return Err(TaskServiceError::InvalidTransition {
                from: task.status,
                to: task.status,
            });
        }
        let mut event = self.event_for(&task, TaskEventType::Log);
        event.message = Some(redact(message.as_ref()));
        self.events.publish(event);
        Ok(())
    }

    pub fn succeed(
        &self,
        task_id: &str,
        message: Option<&str>,
    ) -> Result<TaskRecord, TaskServiceError> {
        self.transition(
            task_id,
            TaskStatus::Succeeded,
            None,
            message.map(redact),
            TaskEventType::Completed,
        )
    }

    pub fn fail(
        &self,
        task_id: &str,
        error_code: ErrorCode,
        message: Option<&str>,
    ) -> Result<TaskRecord, TaskServiceError> {
        self.transition(
            task_id,
            TaskStatus::Failed,
            Some(stable_error_code(error_code).to_owned()),
            message.map(redact),
            TaskEventType::Failed,
        )
    }

    pub fn cancel(&self, task_id: &str) -> Result<TaskRecord, TaskServiceError> {
        let token = self.cancellation_token(task_id)?;
        token.cancel();
        self.transition(
            task_id,
            TaskStatus::Cancelled,
            Some(ERROR_TASK_CANCELLED.to_owned()),
            Some("Task cancelled".to_owned()),
            TaskEventType::Cancelled,
        )
    }

    /// Explicit restart policy: persisted running or confirmation-waiting tasks
    /// cannot have a live process after restart, so they become failed with
    /// `TASK_INTERRUPTED`. Queued tasks remain queued.
    pub fn recover_interrupted(&self) -> Result<usize, TaskServiceError> {
        let candidates = self.list()?;
        let mut recovered = 0;
        for task in candidates {
            if matches!(
                task.status,
                TaskStatus::Running | TaskStatus::WaitingConfirmation
            ) {
                match self.transition(
                    &task.id,
                    TaskStatus::Failed,
                    Some(ERROR_TASK_INTERRUPTED.to_owned()),
                    Some("Task interrupted by application restart".to_owned()),
                    TaskEventType::Failed,
                ) {
                    Ok(_) => recovered += 1,
                    Err(TaskServiceError::InvalidTransition { .. }) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(recovered)
    }

    fn transition(
        &self,
        task_id: &str,
        target: TaskStatus,
        error_code: Option<String>,
        message: Option<String>,
        event_type: TaskEventType,
    ) -> Result<TaskRecord, TaskServiceError> {
        for _ in 0..8 {
            let current = self.get(task_id)?;
            if !current.status.can_transition_to(target) {
                return Err(TaskServiceError::InvalidTransition {
                    from: current.status,
                    to: target,
                });
            }
            let now = self.clock.now();
            let mut next = current.clone();
            next.status = target;
            next.revision += 1;
            if target == TaskStatus::Running && next.started_at.is_none() {
                next.started_at = Some(now.clone());
            }
            if target == TaskStatus::Succeeded {
                next.progress = TaskProgress::Percent(100);
            }
            if target.is_terminal() {
                next.finished_at = Some(now);
                next.error_code = error_code.clone();
            }
            let audit = self.audit_for(&next)?;
            match self
                .repository
                .replace(current.revision, next.clone(), audit)
            {
                Ok(()) => {
                    // Publish only after the atomic persistence boundary. A
                    // disconnected frontend therefore cannot affect completion.
                    let mut event = self.event_for(&next, event_type);
                    event.progress = next.progress.as_percent();
                    event.message = message.clone();
                    if event_type == TaskEventType::Failed {
                        event.error = Some(ApiError {
                            code: api_error_code(next.error_code.as_deref()),
                            message: message.clone().unwrap_or_else(|| "Task failed".to_owned()),
                            retryable: true,
                            details: None,
                        });
                    }
                    self.events.publish(event);
                    if target.is_terminal() {
                        self.cancellations
                            .lock()
                            .expect("cancellation registry mutex poisoned")
                            .remove(task_id);
                    }
                    return Ok(next);
                }
                Err(RepositoryError::Conflict) => continue,
                Err(error) => return Err(map_repository_error(error)),
            }
        }
        Err(TaskServiceError::ConcurrentUpdate)
    }

    fn audit_for(&self, task: &TaskRecord) -> Result<AuditEntry, TaskServiceError> {
        let mut audit = self
            .repository
            .get_audit(&task.id)
            .map_err(map_repository_error)?
            .ok_or_else(|| TaskServiceError::Repository("audit entry missing".to_owned()))?;
        if task.status.is_terminal() {
            audit.finished_at = task.finished_at.clone();
            audit.result = Some(task.status);
            audit.error_code = task.error_code.clone();
        }
        Ok(audit)
    }

    fn event_for(&self, task: &TaskRecord, event_type: TaskEventType) -> TaskEvent {
        TaskEvent::new(
            task.id.clone(),
            task.request_id.clone(),
            self.clock.now(),
            event_type,
        )
    }
}

fn stable_error_code(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::InvalidArgument => "INVALID_ARGUMENT",
        ErrorCode::NotFound => "NOT_FOUND",
        ErrorCode::PathInvalid => "PATH_INVALID",
        ErrorCode::Conflict => "CONFLICT",
        ErrorCode::NetworkError => "NETWORK_ERROR",
        ErrorCode::DependencyMissing => "DEPENDENCY_MISSING",
        ErrorCode::ProtocolMismatch => "PROTOCOL_MISMATCH",
        ErrorCode::MalformedOutput => "MALFORMED_OUTPUT",
        ErrorCode::OutputLimitExceeded => "OUTPUT_LIMIT_EXCEEDED",
        ErrorCode::AuthRequired => "AUTH_REQUIRED",
        ErrorCode::KeyringUnavailable => "KEYRING_UNAVAILABLE",
        ErrorCode::SecurityBlocked => "SECURITY_BLOCKED",
        ErrorCode::ProcessTimeout => "PROCESS_TIMEOUT",
        ErrorCode::ProcessCancelled => "PROCESS_CANCELLED",
        ErrorCode::IoError => "IO_ERROR",
        ErrorCode::DatabaseError => "DATABASE_ERROR",
        ErrorCode::InternalError => "INTERNAL_ERROR",
    }
}

fn api_error_code(code: Option<&str>) -> ErrorCode {
    match code {
        Some("INVALID_ARGUMENT") => ErrorCode::InvalidArgument,
        Some("NOT_FOUND") => ErrorCode::NotFound,
        Some("PATH_INVALID") => ErrorCode::PathInvalid,
        Some("CONFLICT") => ErrorCode::Conflict,
        Some("NETWORK_ERROR") => ErrorCode::NetworkError,
        Some("DEPENDENCY_MISSING") => ErrorCode::DependencyMissing,
        Some("PROTOCOL_MISMATCH") => ErrorCode::ProtocolMismatch,
        Some("MALFORMED_OUTPUT") => ErrorCode::MalformedOutput,
        Some("OUTPUT_LIMIT_EXCEEDED") => ErrorCode::OutputLimitExceeded,
        Some("AUTH_REQUIRED") => ErrorCode::AuthRequired,
        Some("KEYRING_UNAVAILABLE") => ErrorCode::KeyringUnavailable,
        Some("SECURITY_BLOCKED") => ErrorCode::SecurityBlocked,
        Some("PROCESS_TIMEOUT") => ErrorCode::ProcessTimeout,
        Some("PROCESS_CANCELLED") => ErrorCode::ProcessCancelled,
        Some("IO_ERROR") => ErrorCode::IoError,
        Some("DATABASE_ERROR") => ErrorCode::DatabaseError,
        _ => ErrorCode::InternalError,
    }
}

fn map_repository_error(error: RepositoryError) -> TaskServiceError {
    match error {
        RepositoryError::NotFound => TaskServiceError::NotFound("unknown".to_owned()),
        RepositoryError::Conflict => TaskServiceError::ConcurrentUpdate,
        RepositoryError::Storage(message) => TaskServiceError::Repository(redact(&message)),
    }
}

fn format_rfc3339(time: SystemTime) -> String {
    let duration = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = duration.as_secs() as i64;
    let millis = duration.subsec_millis();
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = day_seconds / 3_600;
    let minute = (day_seconds % 3_600) / 60;
    let second = day_seconds % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

// Howard Hinnant's civil calendar conversion, with Unix epoch offset.
fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::thread;

    struct TestClock;
    impl Clock for TestClock {
        fn now(&self) -> String {
            "2026-08-15T06:00:00.000Z".to_owned()
        }
    }

    #[derive(Default)]
    struct TestIds(AtomicU64);
    impl IdGenerator for TestIds {
        fn next_id(&self) -> String {
            format!("id-{}", self.0.fetch_add(1, Ordering::Relaxed))
        }
    }

    fn service() -> (Arc<TaskService>, Arc<InMemoryTaskRepository>, EventBus) {
        let repository = Arc::new(InMemoryTaskRepository::default());
        let events = EventBus::new(16);
        let service = Arc::new(TaskService::with_dependencies(
            repository.clone(),
            events.clone(),
            Arc::new(TestClock),
            Arc::new(TestIds::default()),
        ));
        (service, repository, events)
    }

    fn create(service: &TaskService) -> TaskRecord {
        service
            .create(CreateTask {
                operation_type: "sync".to_owned(),
                project_reference: Some("project-1".to_owned()),
                risk_level: RiskLevel::Medium,
                operation_class: OperationClass::Write,
                actor: "local-user".to_owned(),
                local_session_id: "session-1".to_owned(),
                executable: PathBuf::from("/usr/bin/vv"),
                args: vec![
                    OsString::from("sync"),
                    OsString::from("--token"),
                    OsString::from("repository-secret"),
                ],
                parent_task_id: None,
                retry_of_task_id: None,
            })
            .unwrap()
    }

    #[test]
    fn accepts_legal_transitions_and_rejects_terminal_restart() {
        let (service, _, _) = service();
        let task = create(&service);
        service.start(&task.id).unwrap();
        service.wait_for_confirmation(&task.id, "confirm").unwrap();
        service.resume(&task.id).unwrap();
        service.succeed(&task.id, None).unwrap();
        assert!(matches!(
            service.start(&task.id),
            Err(TaskServiceError::InvalidTransition {
                from: TaskStatus::Succeeded,
                ..
            })
        ));
    }

    #[test]
    fn cancel_sets_token_and_persists_matching_terminal_audit() {
        for initial in [
            TaskStatus::Queued,
            TaskStatus::Running,
            TaskStatus::WaitingConfirmation,
        ] {
            let (service, repository, _) = service();
            let task = create(&service);
            if initial != TaskStatus::Queued {
                service.start(&task.id).unwrap();
            }
            if initial == TaskStatus::WaitingConfirmation {
                service.wait_for_confirmation(&task.id, "safe").unwrap();
            }
            let token = service.cancellation_token(&task.id).unwrap();
            let cancelled = service.cancel(&task.id).unwrap();
            assert!(token.is_cancelled());
            assert_eq!(cancelled.status, TaskStatus::Cancelled);
            let audit = repository.get_audit(&task.id).unwrap().unwrap();
            assert_eq!(audit.result, Some(TaskStatus::Cancelled));
            assert_eq!(audit.finished_at, cancelled.finished_at);
        }
    }

    #[test]
    fn concurrent_progress_updates_are_atomic() {
        let (service, _, _) = service();
        let task = create(&service);
        service.start(&task.id).unwrap();
        let barrier = Arc::new(Barrier::new(9));
        let mut threads = Vec::new();
        for progress in 1..=8 {
            let service = service.clone();
            let task_id = task.id.clone();
            let barrier = barrier.clone();
            threads.push(thread::spawn(move || {
                barrier.wait();
                service
                    .update_progress(&task_id, TaskProgress::Percent(progress), None)
                    .unwrap();
            }));
        }
        barrier.wait();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(service.get(&task.id).unwrap().revision, 9);
    }

    #[test]
    fn secrets_are_redacted_before_repository_and_events() {
        let (service, repository, events) = service();
        let receiver = events.subscribe();
        let task = create(&service);
        assert!(!task.command_preview.contains("repository-secret"));
        assert!(!repository
            .get_audit(&task.id)
            .unwrap()
            .unwrap()
            .command_preview
            .contains("repository-secret"));
        service.start(&task.id).unwrap();
        service
            .update_progress(
                &task.id,
                TaskProgress::Percent(20),
                Some("token=event-secret"),
            )
            .unwrap();
        let events = std::iter::from_fn(|| receiver.try_recv()).collect::<Vec<_>>();
        assert!(events
            .iter()
            .all(|event| !format!("{event:?}").contains("event-secret")));
    }

    #[test]
    fn restart_recovery_fails_active_tasks_but_keeps_queued_tasks() {
        let (service, _, _) = service();
        let running = create(&service);
        let queued = create(&service);
        service.start(&running.id).unwrap();
        assert_eq!(service.recover_interrupted().unwrap(), 1);
        assert_eq!(service.get(&running.id).unwrap().status, TaskStatus::Failed);
        assert_eq!(
            service.get(&running.id).unwrap().error_code.as_deref(),
            Some(ERROR_TASK_INTERRUPTED)
        );
        assert_eq!(service.get(&queued.id).unwrap().status, TaskStatus::Queued);
    }

    #[test]
    fn retry_creates_linked_history_without_overwriting_original() {
        let (service, _, _) = service();
        let original = create(&service);
        service.start(&original.id).unwrap();
        service
            .fail(&original.id, ErrorCode::IoError, Some("failed"))
            .unwrap();

        let retry = service
            .retry(
                &original.id,
                CreateTask {
                    operation_type: original.operation_type.clone(),
                    project_reference: original.project_reference.clone(),
                    risk_level: original.risk_level,
                    operation_class: original.operation_class,
                    actor: "local-user".to_owned(),
                    local_session_id: "session-1".to_owned(),
                    executable: PathBuf::from("/usr/bin/vv"),
                    args: vec![OsString::from("sync")],
                    parent_task_id: None,
                    retry_of_task_id: None,
                },
            )
            .unwrap();

        assert_ne!(retry.id, original.id);
        assert_eq!(
            retry.retry_of_task_id.as_deref(),
            Some(original.id.as_str())
        );
        assert_eq!(retry.status, TaskStatus::Queued);
        assert_eq!(
            service.get(&original.id).unwrap().status,
            TaskStatus::Failed
        );
    }

    #[test]
    fn terminal_event_matches_persisted_terminal_state() {
        let (service, _, events) = service();
        let receiver = events.subscribe();
        let task = create(&service);
        service.start(&task.id).unwrap();
        service.succeed(&task.id, Some("done")).unwrap();
        let streamed = std::iter::from_fn(|| receiver.try_recv()).collect::<Vec<_>>();
        assert!(streamed
            .iter()
            .any(|event| event.event_type == TaskEventType::Completed));
        assert_eq!(service.get(&task.id).unwrap().status, TaskStatus::Succeeded);
    }

    #[test]
    fn status_deserialization_rejects_arbitrary_strings() {
        assert!(serde_json::from_str::<TaskStatus>("\"running\"").is_ok());
        assert!(serde_json::from_str::<TaskStatus>("\"running_but_actually_done\"").is_err());
    }

    #[test]
    fn progress_range_constructor_and_service_reject_values_above_one_hundred() {
        assert_eq!(
            TaskProgress::percent(100).unwrap(),
            TaskProgress::Percent(100)
        );
        assert!(matches!(
            TaskProgress::percent(101),
            Err(TaskServiceError::InvalidProgress(101))
        ));

        let (service, _, _) = service();
        let task = create(&service);
        service.start(&task.id).unwrap();
        assert!(matches!(
            service.update_progress(&task.id, TaskProgress::Percent(255), None),
            Err(TaskServiceError::InvalidProgress(255))
        ));
    }

    #[test]
    fn formats_epoch_as_utc_rfc3339() {
        assert_eq!(format_rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
    }
}
