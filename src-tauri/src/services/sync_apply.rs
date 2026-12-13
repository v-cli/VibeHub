//! Confirmed, staged and rollback-capable Private -> Git synchronization.
//!
//! The service deliberately has no Git commit/push behavior. It only applies a
//! previously generated `SyncPlan`, persists the resulting manifest, and emits
//! a redacted audit summary through injected boundaries.

use blake3::Hasher;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::domain::sync::{DiffKind, PlanBinding, SyncPlan};
use crate::error::{ApiError, ErrorCode};
use crate::repositories::{StoredManifestEntry, StoredSyncManifest, SyncManifestRepository};
use crate::security::redact::redact;
use crate::security::workspace_path::is_link_like;
use crate::services::confirmation::{ConfirmationChallenge, ConfirmationError, ConfirmationStore};
use crate::services::sync_plan::{
    create_bound_sync_plan, plan_binding_is_current, plan_is_expired, plan_token_is_valid,
    SyncPlanContext,
};

const COPY_BUFFER_SIZE: usize = 128 * 1024;
pub const APPLY_CONFIRMATION_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyDeletePolicy {
    Never,
    ConfirmEachRun,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    Skip,
    UsePrivate,
    KeepGit,
    ManualResolved,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncApplyRequest {
    pub task_id: String,
    pub plan: SyncPlan,
    pub context: SyncPlanContext,
    pub selected_paths: Vec<String>,
    pub conflict_resolutions: BTreeMap<String, ConflictResolution>,
    pub delete_policy: ApplyDeletePolicy,
    pub confirm_deletes: bool,
    pub confirm_mirror: bool,
    pub confirmation_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncApplyImpact {
    pub files_to_copy: u64,
    pub files_to_delete: u64,
    pub backup_required: bool,
    pub target_root: String,
    pub git_identity_id: Option<String>,
    pub mirror_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncApplyResult {
    pub copied: u64,
    pub deleted: u64,
    pub skipped: u64,
    pub backup_created: bool,
    pub rollback_performed: bool,
    pub manifest_version: u64,
    pub git_diff_available: bool,
    pub committed: bool,
    pub pushed: bool,
    pub audit_summary: String,
}

pub trait PreSyncSnapshot: Send + Sync {
    /// Capture the destination that will be mutated, not the source payload.
    fn save_pre_sync(&self, target_root: &Path, task_id: &str) -> Result<(), ApiError>;
    fn save_pre_sync_cancellable(
        &self,
        target_root: &Path,
        task_id: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), ApiError> {
        if cancelled() {
            return Err(error(
                ErrorCode::ProcessCancelled,
                "Snapshot cancelled.",
                false,
            ));
        }
        self.save_pre_sync(target_root, task_id)?;
        if cancelled() {
            return Err(error(
                ErrorCode::ProcessCancelled,
                "Snapshot cancelled.",
                false,
            ));
        }
        Ok(())
    }
}

pub trait SyncApplyAudit: Send + Sync {
    fn record(&self, task_id: &str, summary: &str, recovery_available: bool);
}

pub struct NoopSnapshot;
impl PreSyncSnapshot for NoopSnapshot {
    fn save_pre_sync(&self, _source_root: &Path, _task_id: &str) -> Result<(), ApiError> {
        Err(error(ErrorCode::SecurityBlocked, "Verified pre-sync snapshots are unavailable. No sync writes are allowed when a snapshot is requested.", false))
    }
}

pub struct NoopApplyAudit;
impl SyncApplyAudit for NoopApplyAudit {
    fn record(&self, _task_id: &str, _summary: &str, _recovery_available: bool) {}
}

pub struct SyncApplyService<'a, R, S = NoopSnapshot, A = NoopApplyAudit> {
    manifests: &'a R,
    confirmations: &'a ConfirmationStore,
    snapshot: &'a S,
    audit: &'a A,
}

impl<'a, R, S, A> SyncApplyService<'a, R, S, A>
where
    R: SyncManifestRepository,
    S: PreSyncSnapshot,
    A: SyncApplyAudit,
{
    pub fn new(
        manifests: &'a R,
        confirmations: &'a ConfirmationStore,
        snapshot: &'a S,
        audit: &'a A,
    ) -> Self {
        Self {
            manifests,
            confirmations,
            snapshot,
            audit,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn issue_confirmation(
        &self,
        task_id: &str,
        plan: &SyncPlan,
        context: &SyncPlanContext,
        selected_paths: &[String],
        conflict_resolutions: &BTreeMap<String, ConflictResolution>,
        delete_policy: ApplyDeletePolicy,
        confirm_deletes: bool,
        confirm_mirror: bool,
    ) -> Result<(ConfirmationChallenge, SyncApplyImpact), ApiError> {
        let input = ConfirmedInput {
            task_id,
            plan,
            context,
            selected_paths,
            conflict_resolutions,
            delete_policy,
            confirm_deletes,
            confirm_mirror,
        };
        validate_static(&input)?;
        let impact = impact(&input)?;
        let bytes = confirmation_bytes(&input)?;
        let summary = format!(
            "Apply {} copies and {} deletions to the confirmed Git target; backup={}; identity={}",
            impact.files_to_copy,
            impact.files_to_delete,
            impact.backup_required,
            impact.git_identity_id.as_deref().unwrap_or("none")
        );
        Ok((
            self.confirmations
                .issue(task_id, summary, &bytes, APPLY_CONFIRMATION_TTL),
            impact,
        ))
    }

    pub fn apply(
        &self,
        request: SyncApplyRequest,
        auto_snapshot: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<SyncApplyResult, ApiError> {
        let input = ConfirmedInput {
            task_id: &request.task_id,
            plan: &request.plan,
            context: &request.context,
            selected_paths: &request.selected_paths,
            conflict_resolutions: &request.conflict_resolutions,
            delete_policy: request.delete_policy,
            confirm_deletes: request.confirm_deletes,
            confirm_mirror: request.confirm_mirror,
        };
        validate_static(&input)?;
        let bytes = confirmation_bytes(&input)?;
        let confirmed_task = self
            .confirmations
            .consume(&request.confirmation_token, &bytes)
            .map_err(confirmation_error)?;
        if confirmed_task != request.task_id {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "The confirmation is not bound to this task.",
                false,
            ));
        }

        let binding = request.plan.binding.as_ref().ok_or_else(|| {
            error(
                ErrorCode::SecurityBlocked,
                "An unbound sync plan cannot be applied.",
                false,
            )
        })?;
        if plan_is_expired(binding, SystemTime::now()) {
            return Err(error(
                ErrorCode::Conflict,
                "The sync plan has expired. Generate and confirm a new plan.",
                false,
            ));
        }

        let source_root = canonical_directory(Path::new(&binding.source_root), "source")?;
        let target_root = canonical_directory(Path::new(&binding.target_root), "target")?;
        ensure_distinct_roots(&source_root, &target_root)?;
        // Hold through baseline revalidation, writes, Manifest persistence and
        // rollback/cleanup. Fail fast instead of waiting with stale authority.
        let _sync_lease = super::sync_lock::acquire(&[&source_root, &target_root])
            .map_err(|_| error(ErrorCode::Conflict, "Overlapping sync or recovery review is running, or its roots are unavailable. Nothing was written.", true))?;

        let manifest_before = self
            .manifests
            .get_sync_manifest(&binding.pair_id)
            .map_err(|error| error.to_api_error())?;
        let baseline = manifest_before.clone().map(stored_to_domain);
        let current =
            create_bound_sync_plan(&request.context, baseline, true).map_err(|failure| {
                error(
                    failure.code,
                    "The sync plan could not be revalidated.",
                    true,
                )
            })?;
        let current_binding = current.binding.as_ref().expect("bound plan");
        if current_binding.source_version_hash != binding.source_version_hash
            || current_binding.target_version_hash != binding.target_version_hash
        {
            return Err(error(
                ErrorCode::Conflict,
                "Source or target files changed after preview. Nothing was written.",
                false,
            ));
        }

        super::sync_recovery::require_no_pending_recovery(&target_root).map_err(|_| {
            error(ErrorCode::SecurityBlocked, "Recovery inspection failed or an unfinished sync requires manual review. No new sync writes are allowed.", false)
        })?;
        if auto_snapshot {
            self.snapshot
                .save_pre_sync_cancellable(&target_root, &request.task_id, cancelled)?;
            // Snapshot creation can take a long time. Participating locks do
            // not exclude editors, CLI tools or a misbehaving snapshot adapter.
            // Never use the pre-snapshot preview as fresh write authority.
            let after_snapshot = create_bound_sync_plan(
                &request.context,
                manifest_before.clone().map(stored_to_domain),
                true,
            ).map_err(|failure| error(failure.code, "The sync plan could not be revalidated after snapshot creation. Nothing was written by sync.", false))?;
            let after_binding = after_snapshot.binding.as_ref().expect("bound plan");
            if after_binding.source_version_hash != current_binding.source_version_hash
                || after_binding.target_version_hash != current_binding.target_version_hash
            {
                return Err(error(ErrorCode::Conflict, "Source or target changed during snapshot creation. Generate a new preview; nothing was written by sync.", false));
            }
        }
        if cancelled() {
            return Err(error(
                ErrorCode::ProcessCancelled,
                "Sync was cancelled.",
                true,
            ));
        }

        let operations = build_operations(&input, &source_root, &target_root)?;
        let mut staging = StagingArea::create(&target_root)?;
        staging.record_status("applying", &request.task_id, &binding.pair_id)?;
        record_manifest_evidence(
            &staging,
            &request.task_id,
            &binding.pair_id,
            &manifest_before,
            None,
        )?;
        let outcome = stage_and_apply(&operations, &staging, cancelled);
        let (copied, deleted, skipped, backup_created) = match outcome {
            Ok(value) => value,
            Err((failure, rollback_performed)) => {
                // Failure to persist this marker must not hide the original
                // error. An older `applying` marker still requires reconciliation.
                let _ = staging.record_status(
                    if rollback_performed {
                        "failed_rollback_completed"
                    } else {
                        "failed_recovery_required"
                    },
                    &request.task_id,
                    &binding.pair_id,
                );
                let summary = redact(&format!(
                    "sync_apply failed; rollback_performed={rollback_performed}; recovery_artifacts_retained=true; manual_review_required=true"
                ));
                self.audit
                    .record(&request.task_id, &summary, rollback_performed);
                return Err(failure);
            }
        };

        staging.record_status(
            "files_applied_manifest_pending",
            &request.task_id,
            &binding.pair_id,
        )?;
        let verified = create_bound_sync_plan(&request.context, None, true)
            .map_err(|failure| error(failure.code, "Applied files could not be verified.", true))?;
        verify_applied(&operations, &verified)?;
        let latest_manifest = self
            .manifests
            .get_sync_manifest(&binding.pair_id)
            .map_err(|error| error.to_api_error())?;
        if latest_manifest != manifest_before {
            return Err(error(ErrorCode::Conflict, "Manifest changed during sync. Files may have changed; recovery evidence is retained for review.", false));
        }
        let next_version = manifest_before
            .as_ref()
            .map_or(0, |manifest| manifest.version)
            .checked_add(1)
            .ok_or_else(|| {
                error(
                    ErrorCode::Conflict,
                    "Manifest version exhausted; recovery review is required.",
                    false,
                )
            })?;
        let completed_at = timestamp(SystemTime::now());
        let manifest = domain_to_stored(binding, &verified, next_version, &completed_at);
        // Candidate persisted before DB save: interruption can be evaluated
        // against both complete states, not just a phase/version hint.
        record_manifest_evidence(
            &staging,
            &request.task_id,
            &binding.pair_id,
            &manifest_before,
            Some(&manifest),
        )?;
        if !self
            .manifests
            .compare_and_save_sync_manifest(manifest_before.as_ref(), &manifest)
            .map_err(|failure| error(failure.code(), "Manifest commit could not be confirmed. Files may have changed; recovery evidence is retained. Review recovery before retrying.", false))?
        {
            return Err(error(ErrorCode::Conflict, "Manifest changed before commit. Files may have changed; recovery evidence is retained for review.", false));
        }

        staging.record_status(
            "completed_backup_retained",
            &request.task_id,
            &binding.pair_id,
        )?;
        let summary = redact(&format!(
            "sync_apply completed: copied={copied}, deleted={deleted}, skipped={skipped}, backup={backup_created}; Git commit/push not run"
        ));
        self.audit
            .record(&request.task_id, &summary, backup_created);
        // Cleanup is allowed only after verification, manifest persistence and
        // audit dispatch. All earlier error paths retain recovery artifacts.
        // A result that advertises a backup must not immediately delete it.
        // Retention/cleanup will be owned by the recovery catalog.
        staging.cleanup_on_drop = !backup_created;
        Ok(SyncApplyResult {
            copied,
            deleted,
            skipped,
            backup_created,
            rollback_performed: false,
            manifest_version: manifest.version,
            git_diff_available: true,
            committed: false,
            pushed: false,
            audit_summary: summary,
        })
    }
}

struct ConfirmedInput<'a> {
    task_id: &'a str,
    plan: &'a SyncPlan,
    context: &'a SyncPlanContext,
    selected_paths: &'a [String],
    conflict_resolutions: &'a BTreeMap<String, ConflictResolution>,
    delete_policy: ApplyDeletePolicy,
    confirm_deletes: bool,
    confirm_mirror: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmationPayload<'a> {
    task_id: &'a str,
    plan_token: &'a str,
    selected_paths: Vec<&'a str>,
    conflict_resolutions: &'a BTreeMap<String, ConflictResolution>,
    delete_policy: ApplyDeletePolicy,
    confirm_deletes: bool,
    confirm_mirror: bool,
}

fn confirmation_bytes(input: &ConfirmedInput<'_>) -> Result<Vec<u8>, ApiError> {
    let binding = input.plan.binding.as_ref().ok_or_else(|| {
        error(
            ErrorCode::SecurityBlocked,
            "An unbound sync plan cannot be confirmed.",
            false,
        )
    })?;
    let mut selected = input
        .selected_paths
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    selected.sort_unstable();
    serde_json::to_vec(&ConfirmationPayload {
        task_id: input.task_id,
        plan_token: &binding.plan_token,
        selected_paths: selected,
        conflict_resolutions: input.conflict_resolutions,
        delete_policy: input.delete_policy,
        confirm_deletes: input.confirm_deletes,
        confirm_mirror: input.confirm_mirror,
    })
    .map_err(|_| {
        error(
            ErrorCode::InternalError,
            "Confirmation could not be created.",
            false,
        )
    })
}

fn validate_static(input: &ConfirmedInput<'_>) -> Result<(), ApiError> {
    let binding = input.plan.binding.as_ref().ok_or_else(|| {
        error(
            ErrorCode::SecurityBlocked,
            "The sync plan is not bound.",
            false,
        )
    })?;
    if !plan_token_is_valid(binding) || !plan_binding_is_current(binding, input.context) {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "The sync plan binding is invalid or stale.",
            false,
        ));
    }
    if plan_is_expired(binding, SystemTime::now()) {
        return Err(error(
            ErrorCode::Conflict,
            "The sync plan has expired.",
            false,
        ));
    }
    let selected = normalized_selected(input.selected_paths)?;
    if input
        .plan
        .items
        .iter()
        .any(|item| item.kind == DiffKind::Sensitive && selected.contains(&item.relative_path))
    {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Sensitive files cannot be selected for apply.",
            false,
        ));
    }
    if input.delete_policy == ApplyDeletePolicy::ConfirmEachRun && !input.confirm_deletes {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Deletion requires an explicit per-run confirmation.",
            false,
        ));
    }
    if input.delete_policy == ApplyDeletePolicy::Mirror
        && (!input.confirm_deletes || !input.confirm_mirror)
    {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Mirror mode requires both deletion and advanced mirror confirmation.",
            false,
        ));
    }
    for item in input
        .plan
        .items
        .iter()
        .filter(|item| item.kind == DiffKind::Conflict)
    {
        if !input.conflict_resolutions.contains_key(&item.relative_path) {
            return Err(error(
                ErrorCode::Conflict,
                "Every conflict requires an explicit resolution.",
                false,
            ));
        }
    }
    Ok(())
}

fn impact(input: &ConfirmedInput<'_>) -> Result<SyncApplyImpact, ApiError> {
    let selected = normalized_selected(input.selected_paths)?;
    let mut copies = 0;
    let mut deletes = 0;
    for item in &input.plan.items {
        let is_copy = (matches!(item.kind, DiffKind::Added | DiffKind::Modified)
            && selected.contains(&item.relative_path))
            || (item.kind == DiffKind::Conflict
                && input.conflict_resolutions.get(&item.relative_path)
                    == Some(&ConflictResolution::UsePrivate));
        if is_copy {
            copies += 1;
        } else if item.kind == DiffKind::Deleted
            && input.delete_policy != ApplyDeletePolicy::Never
            && selected.contains(&item.relative_path)
        {
            deletes += 1;
        }
    }
    let binding = input.plan.binding.as_ref().expect("validated binding");
    Ok(SyncApplyImpact {
        files_to_copy: copies,
        files_to_delete: deletes,
        backup_required: input.plan.items.iter().any(|item| {
            selected.contains(&item.relative_path)
                && (item.target.is_some() || item.kind == DiffKind::Deleted)
        }),
        target_root: binding.target_root.clone(),
        git_identity_id: binding.git_identity_id.clone(),
        mirror_mode: input.delete_policy == ApplyDeletePolicy::Mirror,
    })
}

#[derive(Debug)]
enum Operation {
    Copy {
        relative: String,
        source: PathBuf,
        target: PathBuf,
        expected_source_hash: String,
        expected_target_hash: Option<String>,
    },
    Delete {
        relative: String,
        target: PathBuf,
        expected_target_hash: String,
    },
    Skip,
}

fn build_operations(
    input: &ConfirmedInput<'_>,
    source_root: &Path,
    target_root: &Path,
) -> Result<Vec<Operation>, ApiError> {
    let selected = normalized_selected(input.selected_paths)?;
    let mut operations = Vec::new();
    for item in &input.plan.items {
        let conflict = input.conflict_resolutions.get(&item.relative_path);
        let copy = (matches!(item.kind, DiffKind::Added | DiffKind::Modified)
            && selected.contains(&item.relative_path))
            || (item.kind == DiffKind::Conflict
                && conflict == Some(&ConflictResolution::UsePrivate));
        let delete = item.kind == DiffKind::Deleted
            && input.delete_policy != ApplyDeletePolicy::Never
            && selected.contains(&item.relative_path);
        if (copy || delete)
            && crate::security::sync_boundary::is_internal_sync_path(&item.relative_path)
        {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "Internal metadata cannot be modified by sync.",
                false,
            ));
        }
        if copy {
            let source = safe_existing_file(source_root, &item.relative_path)?;
            let target = safe_destination(target_root, &item.relative_path)?;
            let expected_source_hash = item
                .source
                .as_ref()
                .and_then(|metadata| metadata.content_hash.clone())
                .ok_or_else(|| {
                    error(
                        ErrorCode::Conflict,
                        "Selected source hash is missing.",
                        false,
                    )
                })?;
            let expected_target_hash = item
                .target
                .as_ref()
                .and_then(|metadata| metadata.content_hash.clone());
            operations.push(Operation::Copy {
                relative: item.relative_path.clone(),
                source,
                target,
                expected_source_hash,
                expected_target_hash,
            });
        } else if delete {
            let target = safe_existing_file(target_root, &item.relative_path)?;
            let expected_target_hash = item
                .target
                .as_ref()
                .and_then(|metadata| metadata.content_hash.clone())
                .ok_or_else(|| {
                    error(ErrorCode::Conflict, "Delete target hash is missing.", false)
                })?;
            operations.push(Operation::Delete {
                relative: item.relative_path.clone(),
                target,
                expected_target_hash,
            });
        } else if item.kind == DiffKind::Conflict
            && matches!(conflict, Some(ConflictResolution::ManualResolved))
        {
            let source_hash = item
                .source
                .as_ref()
                .and_then(|value| value.content_hash.as_deref());
            let target_hash = item
                .target
                .as_ref()
                .and_then(|value| value.content_hash.as_deref());
            if source_hash != target_hash || source_hash.is_none() {
                return Err(error(
                    ErrorCode::Conflict,
                    "A manually resolved conflict must have identical source and target hashes.",
                    false,
                ));
            }
            operations.push(Operation::Skip);
        } else if item.kind == DiffKind::Conflict {
            operations.push(Operation::Skip);
        }
    }
    Ok(operations)
}

struct StagingArea {
    cleanup_on_drop: bool,
    target_root: PathBuf,
    root: PathBuf,
    staged: PathBuf,
    backup: PathBuf,
}

impl StagingArea {
    fn record_status(&self, phase: &str, task_id: &str, pair_id: &str) -> Result<(), ApiError> {
        let bytes = serde_json::to_vec_pretty(&super::sync_recovery::RecoveryStatus {
            schema_version: 1,
            phase: phase.to_owned(),
            task_id: task_id.to_owned(),
            pair_id: pair_id.to_owned(),
            target_root: self.target_root.clone(),
            updated_at: timestamp(SystemTime::now()),
            automatic_replay_allowed: false,
        })
        .map_err(|_| {
            error(
                ErrorCode::InternalError,
                "Recovery status could not be serialized.",
                false,
            )
        })?;
        super::safe_write::atomic_write(&self.root.join("status.json"), &bytes).map_err(io_error)
    }

    fn create(target_root: &Path) -> Result<Self, ApiError> {
        let parent = target_root.parent().ok_or_else(|| {
            error(
                ErrorCode::PathInvalid,
                "The target root has no safe parent.",
                false,
            )
        })?;
        let root = parent.join(format!(".vibegui-sync-{}", Uuid::new_v4()));
        super::safe_write::create_private_dir(&root).map_err(io_error)?;
        let staged = root.join("staged");
        let backup = root.join("backup");
        fs::create_dir(&staged).map_err(io_error)?;
        fs::create_dir(&backup).map_err(io_error)?;
        // Persist catalog discoverability before allowing target mutations.
        // Failure leaves any created directory in place for conservative review.
        super::safe_write::sync_directory(&root).map_err(io_error)?;
        super::safe_write::sync_directory(parent).map_err(io_error)?;
        Ok(Self {
            cleanup_on_drop: false,
            target_root: target_root.to_owned(),
            root,
            staged,
            backup,
        })
    }
}

impl Drop for StagingArea {
    fn drop(&mut self) {
        if self.cleanup_on_drop {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

#[derive(Debug)]
enum JournalEntry {
    Replaced {
        target: PathBuf,
        backup: PathBuf,
        before: String,
        applied: String,
    },
    Created {
        target: PathBuf,
        applied: String,
    },
    Deleted {
        target: PathBuf,
        backup: PathBuf,
        before: String,
    },
}

fn record_manifest_evidence(
    staging: &StagingArea,
    task_id: &str,
    pair_id: &str,
    before: &Option<StoredSyncManifest>,
    after: Option<&StoredSyncManifest>,
) -> Result<(), ApiError> {
    let evidence = serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 1,
        "automaticReplayAllowed": false,
        "taskId": task_id,
        "pairId": pair_id,
        "targetRoot": staging.target_root,
        "before": before,
        // Null means not yet verified, NOT a requested database deletion.
        "afterCandidate": after,
    }))
    .map_err(|_| {
        error(
            ErrorCode::IoError,
            "Could not encode Manifest recovery evidence.",
            false,
        )
    })?;
    super::safe_write::atomic_write(&staging.root.join("manifest-recovery.json"), &evidence)
        .map_err(|_| {
            error(
                ErrorCode::IoError,
                "Could not persist Manifest recovery evidence; manual review may be required.",
                false,
            )
        })
}

fn stage_and_apply(
    operations: &[Operation],
    staging: &StagingArea,
    cancelled: &dyn Fn() -> bool,
) -> Result<(u64, u64, u64, bool), (ApiError, bool)> {
    let mut staged_files = BTreeMap::new();
    for operation in operations {
        if cancelled() {
            return Err((
                error(ErrorCode::ProcessCancelled, "Sync was cancelled.", true),
                false,
            ));
        }
        if let Operation::Copy {
            relative,
            source,
            expected_source_hash,
            ..
        } = operation
        {
            let staged = staging.staged.join(relative);
            if let Some(parent) = staged.parent() {
                super::safe_write::create_directories(parent)
                    .map_err(|failure| (io_error(failure), false))?;
            }
            let copied_hash = stream_copy_hash(source, &staged, cancelled).map_err(|failure| {
                let api = if failure.kind() == io::ErrorKind::Interrupted {
                    error(
                        ErrorCode::ProcessCancelled,
                        "Sync staging cancelled; no target files were changed.",
                        false,
                    )
                } else {
                    io_error(failure)
                };
                (api, false)
            })?;
            if &copied_hash != expected_source_hash {
                return Err((
                    error(
                        ErrorCode::Conflict,
                        "A source file changed during staging.",
                        false,
                    ),
                    false,
                ));
            }
            staged_files.insert(relative.clone(), staged);
        }
    }

    // Persist the intended operation mapping before the first target rename.
    // This is recovery evidence, not yet an automatic replay protocol: an
    // interrupted entry must be reconciled against actual file hashes.
    let recovery_entries = operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::Copy {
                relative,
                target,
                expected_source_hash,
                expected_target_hash,
                ..
            } => Some(serde_json::json!({
                "kind": "copy", "relative": relative, "target": target,
                "backup": staging.backup.join(relative),
                "expectedBefore": expected_target_hash, "expectedAfter": expected_source_hash,
            })),
            Operation::Delete {
                relative,
                target,
                expected_target_hash,
            } => Some(serde_json::json!({
                "kind": "delete", "relative": relative, "target": target,
                "backup": staging.backup.join(relative), "expectedBefore": expected_target_hash,
            })),
            Operation::Skip => None,
        })
        .collect::<Vec<_>>();
    let evidence = serde_json::to_vec_pretty(&serde_json::json!({
        "schemaVersion": 1, "automaticReplayAllowed": false, "entries": recovery_entries,
    }))
    .map_err(|_| {
        (
            error(
                ErrorCode::InternalError,
                "Recovery evidence could not be serialized.",
                false,
            ),
            false,
        )
    })?;
    super::safe_write::atomic_write(&staging.root.join("recovery.json"), &evidence)
        .map_err(|failure| (io_error(failure), false))?;

    let mut journal = Vec::new();
    let mut copied = 0;
    let mut deleted = 0;
    let mut skipped = 0;
    for operation in operations {
        if cancelled() {
            let rolled_back = rollback(&journal);
            return Err((
                error(ErrorCode::ProcessCancelled, "Sync was cancelled.", true),
                rolled_back,
            ));
        }
        let result: Result<(), ApiError> = (|| match operation {
            Operation::Skip => {
                skipped += 1;
                Ok(())
            }
            Operation::Copy {
                relative,
                target,
                expected_target_hash,
                expected_source_hash,
                ..
            } => {
                verify_target_state(target, expected_target_hash.as_deref())?;
                ensure_parent_chain_safe(target)?;
                if let Some(parent) = target.parent() {
                    super::safe_write::create_directories(parent).map_err(io_error)?;
                }
                let staged = &staged_files[relative];
                if target.exists() {
                    let before_hash = expected_target_hash.clone().ok_or_else(|| {
                        error(
                            ErrorCode::Conflict,
                            "Target appeared after verification; no replacement authorized.",
                            false,
                        )
                    })?;
                    let backup = staging.backup.join(relative);
                    if let Some(parent) = backup.parent() {
                        super::safe_write::create_directories(parent).map_err(io_error)?;
                    }
                    fs::rename(target, &backup).map_err(io_error)?;
                    journal.push(JournalEntry::Replaced {
                        target: target.clone(),
                        backup: backup.clone(),
                        before: before_hash,
                        applied: expected_source_hash.clone(),
                    });
                    super::safe_write::sync_rename_parents(target, &backup).map_err(io_error)?;
                } else {
                    journal.push(JournalEntry::Created {
                        target: target.clone(),
                        applied: expected_source_hash.clone(),
                    });
                }
                fs::rename(staged, target).map_err(io_error)?;
                super::safe_write::sync_rename_parents(staged, target).map_err(io_error)?;
                copied += 1;
                Ok(())
            }
            Operation::Delete {
                relative,
                target,
                expected_target_hash,
            } => {
                verify_target_state(target, Some(expected_target_hash))?;
                let backup = staging.backup.join(relative);
                if let Some(parent) = backup.parent() {
                    super::safe_write::create_directories(parent).map_err(io_error)?;
                }
                fs::rename(target, &backup).map_err(io_error)?;
                journal.push(JournalEntry::Deleted {
                    target: target.clone(),
                    backup: backup.clone(),
                    before: expected_target_hash.clone(),
                });
                super::safe_write::sync_rename_parents(target, &backup).map_err(io_error)?;
                deleted += 1;
                Ok(())
            }
        })();
        if let Err(failure) = result {
            let rolled_back = rollback(&journal);
            return Err((failure, rolled_back));
        }
    }
    Ok((copied, deleted, skipped, !journal.is_empty()))
}

fn rollback(journal: &[JournalEntry]) -> bool {
    let mut success = true;
    for entry in journal.iter().rev() {
        let result = match entry {
            JournalEntry::Created { target, applied } => (|| {
                if let Some(current) = rollback_hash(target)? {
                    if &current != applied {
                        return Err(io::Error::other(
                            "External target change blocks rollback deletion",
                        ));
                    }
                    fs::remove_file(target)?;
                    super::safe_write::sync_directory(target.parent().expect("target parent"))?;
                }
                Ok(())
            })(),
            JournalEntry::Replaced {
                target,
                backup,
                before,
                applied,
            } => guarded_restore(backup, target, before, Some(applied)),
            JournalEntry::Deleted {
                target,
                backup,
                before,
            } => guarded_restore(backup, target, before, None),
        };
        success &= result.is_ok();
    }
    success
}

fn rollback_hash(path: &Path) -> io::Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
        Ok(meta) if is_link_like(&meta) || !meta.is_file() => {
            Err(io::Error::other("Unsafe rollback payload"))
        }
        Ok(_) => hash_file(path).map(Some),
    }
}
fn guarded_restore(
    backup: &Path,
    target: &Path,
    before: &str,
    applied: Option<&String>,
) -> io::Result<()> {
    if rollback_hash(backup)?.as_deref() != Some(before) {
        return Err(io::Error::other("Backup no longer matches original"));
    }
    let current = rollback_hash(target)?;
    if current.as_deref() == Some(before) {
        return Ok(());
    }
    if current.is_some() && current.as_ref() != applied {
        return Err(io::Error::other("External target change blocks rollback"));
    }
    restore_backup_copy(backup, target)
}

/// Preserve the only original copy even if replacement/flush/verification
/// fails. No pre-delete: failed preparation must leave the current target intact.
fn restore_backup_copy(backup: &Path, target: &Path) -> io::Result<()> {
    ensure_parent_chain_safe(target)
        .map_err(|_| io::Error::other("Unsafe rollback target parent"))?;
    if let Ok(meta) = fs::symlink_metadata(target) {
        if is_link_like(&meta) || !meta.is_file() {
            return Err(io::Error::other("Unsafe rollback target"));
        }
    }
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("Missing rollback parent"))?;
    super::safe_write::create_directories(parent)?;
    let staged = parent.join(format!(".vibegui-write-{}", Uuid::new_v4()));
    let result = (|| {
        let expected = stream_copy_hash(backup, &staged, &|| false)?;
        if hash_file(&staged)? != expected {
            return Err(io::Error::other("Rollback copy verification failed"));
        }
        fs::rename(&staged, target)?;
        super::safe_write::sync_directory(parent)?;
        if hash_file(target)? != expected {
            return Err(io::Error::other("Rollback target verification failed"));
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result
}

fn verify_applied(operations: &[Operation], plan: &SyncPlan) -> Result<(), ApiError> {
    let entries = &plan.manifest.entries;
    for operation in operations {
        match operation {
            Operation::Copy {
                relative,
                expected_source_hash,
                ..
            } => {
                let target_hash = entries
                    .get(relative)
                    .and_then(|entry| entry.target_hash.as_ref());
                if target_hash != Some(expected_source_hash) {
                    return Err(error(
                        ErrorCode::IoError,
                        "Target verification failed.",
                        true,
                    ));
                }
            }
            Operation::Delete { relative, .. } if entries.contains_key(relative) => {
                return Err(error(
                    ErrorCode::IoError,
                    "Deletion verification failed.",
                    true,
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn normalized_selected(paths: &[String]) -> Result<BTreeSet<String>, ApiError> {
    let mut result = BTreeSet::new();
    for path in paths {
        validate_relative(path)?;
        result.insert(path.clone());
    }
    Ok(result)
}

fn validate_relative(relative: &str) -> Result<(), ApiError> {
    let path = Path::new(relative);
    if relative.is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "An unsafe relative path was rejected.",
            false,
        ));
    }
    Ok(())
}

fn safe_existing_file(root: &Path, relative: &str) -> Result<PathBuf, ApiError> {
    validate_relative(relative)?;
    let candidate = root.join(relative);
    ensure_parent_chain_safe(&candidate)?;
    let metadata = fs::symlink_metadata(&candidate).map_err(io_error)?;
    if is_link_like(&metadata) || !metadata.is_file() {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Links and non-files cannot be synchronized.",
            false,
        ));
    }
    let canonical = fs::canonicalize(&candidate).map_err(io_error)?;
    if !canonical.starts_with(root) {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "A path escaped its workspace root.",
            false,
        ));
    }
    Ok(canonical)
}

fn safe_destination(root: &Path, relative: &str) -> Result<PathBuf, ApiError> {
    validate_relative(relative)?;
    let candidate = root.join(relative);
    ensure_parent_chain_safe(&candidate)?;
    if candidate.exists() {
        let metadata = fs::symlink_metadata(&candidate).map_err(io_error)?;
        if is_link_like(&metadata) || !metadata.is_file() {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "The target is a link or non-file.",
                false,
            ));
        }
    }
    Ok(candidate)
}

fn ensure_parent_chain_safe(path: &Path) -> Result<(), ApiError> {
    let mut current = path.parent();
    while let Some(parent) = current {
        if parent.exists() {
            let metadata = fs::symlink_metadata(parent).map_err(io_error)?;
            if is_link_like(&metadata) {
                return Err(error(
                    ErrorCode::SecurityBlocked,
                    "A target parent is a link or junction.",
                    false,
                ));
            }
        }
        current = parent.parent();
    }
    Ok(())
}

fn verify_target_state(path: &Path, expected_hash: Option<&str>) -> Result<(), ApiError> {
    match expected_hash {
        None if path.exists() => Err(error(
            ErrorCode::Conflict,
            "A target file appeared after confirmation.",
            false,
        )),
        None => Ok(()),
        Some(_) if !path.exists() => Err(error(
            ErrorCode::Conflict,
            "A target file disappeared after confirmation.",
            false,
        )),
        Some(expected) => {
            let actual = hash_file(path).map_err(io_error)?;
            if actual != expected {
                Err(error(
                    ErrorCode::Conflict,
                    "A target file changed after confirmation.",
                    false,
                ))
            } else {
                Ok(())
            }
        }
    }
}

fn stream_copy_hash(
    source: &Path,
    destination: &Path,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<String> {
    let before = fs::symlink_metadata(source)?;
    if is_link_like(&before) || !before.is_file() {
        return Err(io::Error::other("Source is not a plain file"));
    }
    let input = File::open(source)?;
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let output = options.open(destination)?;
    let mut reader = BufReader::with_capacity(COPY_BUFFER_SIZE, input);
    let mut writer = BufWriter::with_capacity(COPY_BUFFER_SIZE, output);
    let mut hasher = Hasher::new();
    let mut buffer = [0_u8; COPY_BUFFER_SIZE];
    loop {
        if cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Staging cancelled",
            ));
        }
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
        hasher.update(&buffer[..read]);
    }
    writer.flush()?;
    writer.get_ref().set_permissions(before.permissions())?;
    writer.get_ref().sync_all()?;
    super::safe_write::sync_directory(
        destination
            .parent()
            .ok_or_else(|| io::Error::other("Missing staging parent"))?,
    )?;
    let after = fs::symlink_metadata(source)?;
    if is_link_like(&after)
        || !after.is_file()
        || metadata_changed(&before, &after)
        || before.permissions() != after.permissions()
    {
        return Err(io::Error::other("source changed while copying"));
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn hash_file(path: &Path) -> io::Result<String> {
    let mut reader = BufReader::with_capacity(COPY_BUFFER_SIZE, File::open(path)?);
    let mut hasher = Hasher::new();
    let mut buffer = [0_u8; COPY_BUFFER_SIZE];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn metadata_changed(before: &Metadata, after: &Metadata) -> bool {
    before.len() != after.len() || before.modified().ok() != after.modified().ok()
}

fn canonical_directory(path: &Path, label: &str) -> Result<PathBuf, ApiError> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(error(
            ErrorCode::PathInvalid,
            "A workspace root is unavailable.",
            false,
        ));
    }
    fs::canonicalize(path).map_err(|_| {
        error(
            ErrorCode::SecurityBlocked,
            &format!("The {label} root is unsafe."),
            false,
        )
    })
}

fn ensure_distinct_roots(source: &Path, target: &Path) -> Result<(), ApiError> {
    if source == target || source.starts_with(target) || target.starts_with(source) {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Source and target roots must be distinct and non-nested.",
            false,
        ));
    }
    Ok(())
}

fn stored_to_domain(stored: StoredSyncManifest) -> crate::domain::sync::SyncManifest {
    crate::domain::sync::SyncManifest {
        entries: stored
            .entries
            .into_iter()
            .map(|(path, entry)| {
                (
                    path.clone(),
                    crate::domain::sync::ManifestEntry {
                        relative_path: path,
                        size: entry.size,
                        mtime_ms: entry.mtime_ms,
                        content_hash: entry.content_hash,
                        source_hash: entry.source_hash,
                        target_hash: entry.target_hash,
                        last_synced_at: Some(entry.last_synced_at),
                    },
                )
            })
            .collect(),
    }
}

fn domain_to_stored(
    old_binding: &PlanBinding,
    verified: &SyncPlan,
    version: u64,
    completed_at: &str,
) -> StoredSyncManifest {
    let binding = verified.binding.as_ref().expect("verified binding");
    StoredSyncManifest {
        pair_id: old_binding.pair_id.clone(),
        version,
        source_version_hash: binding.source_version_hash.clone(),
        target_version_hash: binding.target_version_hash.clone(),
        profile_version_hash: binding.profile_version_hash.clone(),
        identity_version_hash: binding.identity_version_hash.clone(),
        last_synced_at: completed_at.to_owned(),
        created_at: completed_at.to_owned(),
        entries: verified
            .manifest
            .entries
            .iter()
            .map(|(path, entry)| {
                (
                    path.clone(),
                    StoredManifestEntry {
                        relative_path: path.clone(),
                        size: entry.size,
                        mtime_ms: entry.mtime_ms,
                        content_hash: entry.content_hash.clone(),
                        source_hash: entry.source_hash.clone(),
                        target_hash: entry.target_hash.clone(),
                        last_synced_at: completed_at.to_owned(),
                    },
                )
            })
            .collect(),
    }
}

fn confirmation_error(failure: ConfirmationError) -> ApiError {
    let message = match failure {
        ConfirmationError::NotFoundOrUsed => "The confirmation token is invalid or already used.",
        ConfirmationError::Expired => "The confirmation token has expired.",
        ConfirmationError::PlanChanged => "The confirmed sync operation changed.",
    };
    error(ErrorCode::SecurityBlocked, message, false)
}

fn io_error(_failure: io::Error) -> ApiError {
    error(
        ErrorCode::IoError,
        "The sync filesystem operation failed.",
        true,
    )
}

fn error(code: ErrorCode, message: &str, retryable: bool) -> ApiError {
    ApiError {
        code,
        message: message.to_owned(),
        retryable,
        details: None,
    }
}

fn timestamp(time: SystemTime) -> String {
    let millis = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("unix-ms:{millis}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn staging_survives_failure_until_explicit_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let staging = super::StagingArea::create(&target).unwrap();
        let retained = staging.root.clone();
        std::fs::write(staging.backup.join("0"), b"original").unwrap();
        staging.record_status("applying", "task", "pair").unwrap();
        staging
            .record_status("files_applied_manifest_pending", "task", "pair")
            .unwrap();
        let status: serde_json::Value =
            serde_json::from_slice(&std::fs::read(retained.join("status.json")).unwrap()).unwrap();
        assert_eq!(status["phase"], "files_applied_manifest_pending");
        assert_eq!(status["automaticReplayAllowed"], false);
        drop(staging);
        assert_eq!(
            std::fs::read(retained.join("backup/0")).unwrap(),
            b"original"
        );
        let mut staging = super::StagingArea::create(&target).unwrap();
        let cleaned = staging.root.clone();
        staging.cleanup_on_drop = true;
        drop(staging);
        assert!(!cleaned.exists());
    }

    use super::*;
    use crate::repositories::RepositoryResult;
    use std::sync::Mutex;
    use tempfile::TempDir;

    #[derive(Default)]
    struct MemoryManifest(Mutex<Option<StoredSyncManifest>>);
    impl SyncManifestRepository for MemoryManifest {
        fn compare_and_save_sync_manifest(
            &self,
            expected: Option<&StoredSyncManifest>,
            manifest: &StoredSyncManifest,
        ) -> RepositoryResult<bool> {
            let mut state = self.0.lock().unwrap();
            if state.as_ref() != expected {
                return Ok(false);
            }
            *state = Some(manifest.clone());
            Ok(true)
        }
        fn get_sync_manifest(
            &self,
            _pair_id: &str,
        ) -> RepositoryResult<Option<StoredSyncManifest>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save_sync_manifest(&self, manifest: &StoredSyncManifest) -> RepositoryResult<()> {
            *self.0.lock().unwrap() = Some(manifest.clone());
            Ok(())
        }
    }

    fn setup() -> (TempDir, PathBuf, PathBuf, SyncPlanContext, SyncPlan) {
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("private");
        let target = temp.path().join("git");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(source.join("safe ; $(name).txt"), b"new content").unwrap();
        fs::write(source.join("modified.txt"), b"private").unwrap();
        fs::write(target.join("modified.txt"), b"git old").unwrap();
        fs::write(target.join("target-only.txt"), b"keep by default").unwrap();
        let context = SyncPlanContext {
            pair_id: "pair-1".into(),
            source_root: source.to_string_lossy().into(),
            target_root: target.to_string_lossy().into(),
            profile_id: "profile-1".into(),
            git_identity_id: Some("identity-1".into()),
            profile_version: 1,
            identity_version: "v1".into(),
            include_rules: Vec::new(),
            exclude_rules: Vec::new(),
            sensitive_rules: Vec::new(),
            required_rules: Vec::new(),
            preserved_rules: Vec::new(),
            forbidden_rules: Vec::new(),
        };
        let plan = create_bound_sync_plan(&context, None, true).unwrap();
        assert_eq!(
            plan.items
                .iter()
                .find(|item| item.relative_path == "modified.txt")
                .unwrap()
                .kind,
            DiffKind::Modified
        );
        (temp, source, target, context, plan)
    }

    fn request<R: SyncManifestRepository, S: PreSyncSnapshot, A: SyncApplyAudit>(
        service: &SyncApplyService<'_, R, S, A>,
        context: SyncPlanContext,
        plan: SyncPlan,
        selected: Vec<String>,
    ) -> SyncApplyRequest {
        // First-pair different contents are conflicts, not implicit overwrites.
        // These legacy test cases explicitly choose Private for selected conflicts.
        let resolutions: BTreeMap<String, ConflictResolution> = plan
            .items
            .iter()
            .filter(|item| item.kind == DiffKind::Conflict)
            .map(|item| {
                (
                    item.relative_path.clone(),
                    if selected.contains(&item.relative_path) {
                        ConflictResolution::UsePrivate
                    } else {
                        ConflictResolution::Skip
                    },
                )
            })
            .collect();
        let (challenge, _) = service
            .issue_confirmation(
                "task-1",
                &plan,
                &context,
                &selected,
                &resolutions,
                ApplyDeletePolicy::Never,
                false,
                false,
            )
            .unwrap();
        SyncApplyRequest {
            task_id: "task-1".into(),
            plan,
            context,
            selected_paths: selected,
            conflict_resolutions: resolutions,
            delete_policy: ApplyDeletePolicy::Never,
            confirm_deletes: false,
            confirm_mirror: false,
            confirmation_token: challenge.token,
        }
    }

    #[cfg(unix)]
    struct FailingCommit {
        state: MemoryManifest,
        conflict: bool,
        committed_before_error: bool,
        calls: std::sync::atomic::AtomicUsize,
    }
    #[cfg(unix)]
    impl SyncManifestRepository for FailingCommit {
        fn get_sync_manifest(&self, pair: &str) -> RepositoryResult<Option<StoredSyncManifest>> {
            self.state.get_sync_manifest(pair)
        }
        fn save_sync_manifest(&self, _: &StoredSyncManifest) -> RepositoryResult<()> {
            panic!("Ordinary apply must use CAS, not unconditional save")
        }
        fn compare_and_save_sync_manifest(
            &self,
            _: Option<&StoredSyncManifest>,
            candidate: &StoredSyncManifest,
        ) -> RepositoryResult<bool> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.conflict {
                let mut external = candidate.clone();
                external.source_version_hash = "external-commit".into();
                self.state.save_sync_manifest(&external)?;
                Ok(false)
            } else {
                if self.committed_before_error {
                    self.state.save_sync_manifest(candidate)?;
                }
                Err(crate::repositories::RepositoryError::database(
                    "injected DB failure: sensitive diagnostic",
                ))
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn commit_failures_retain_reconcilable_evidence_and_block_retry() {
        use super::super::{
            manifest_recovery::{classify, ManifestState},
            sync_reconcile::{review, ContentState},
            sync_recovery,
        };
        for (conflict, committed_before_error) in [(false, false), (true, false), (false, true)] {
            let (_temp, source, target, context, plan) = setup();
            let manifests = FailingCommit {
                state: MemoryManifest::default(),
                conflict,
                committed_before_error,
                calls: Default::default(),
            };
            let confirmations = ConfirmationStore::default();
            let service =
                SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
            let failure = service
                .apply(
                    request(&service, context.clone(), plan, vec!["modified.txt".into()]),
                    false,
                    &|| false,
                )
                .unwrap_err();
            assert_eq!(
                failure.code,
                if conflict {
                    ErrorCode::Conflict
                } else {
                    ErrorCode::DatabaseError
                }
            );
            assert!(!failure.retryable);
            assert!(failure.message.contains("Files may have changed"));
            assert!(!failure.message.contains("sensitive diagnostic"));
            assert_eq!(fs::read(target.join("modified.txt")).unwrap(), b"private");
            let records = sync_recovery::inspect(&target).unwrap();
            assert_eq!(records.len(), 1);
            assert!(records[0].requires_review);
            let directory = records[0].directory.canonicalize().unwrap();
            let canonical_target = target.canonicalize().unwrap();
            let status: serde_json::Value =
                serde_json::from_slice(&fs::read(directory.join("status.json")).unwrap()).unwrap();
            assert_eq!(status["phase"], "files_applied_manifest_pending");
            let files = review(&directory, &canonical_target).unwrap();
            assert_eq!(files[0].state, ContentState::AppliedMatches);
            assert!(files[0].backup_matches_original);
            assert_eq!(
                fs::read(directory.join("backup/modified.txt")).unwrap(),
                b"git old"
            );
            let current = manifests.get_sync_manifest("pair-1").unwrap();
            assert_eq!(
                classify(&directory, &canonical_target, "pair-1", current.as_ref()),
                if conflict {
                    ManifestState::Diverged
                } else if committed_before_error {
                    ManifestState::CandidateMatches
                } else {
                    ManifestState::OriginalMatches
                }
            );
            let evidence: serde_json::Value = serde_json::from_slice(
                &fs::read(directory.join("manifest-recovery.json")).unwrap(),
            )
            .unwrap();
            assert!(evidence["before"].is_null());
            assert!(!evidence["afterCandidate"].is_null());
            // A fresh confirmation must not bypass retained recovery state.
            fs::write(source.join("modified.txt"), b"next edit").unwrap();
            let next = create_bound_sync_plan(&context, None, true).unwrap();
            let blocked = service
                .apply(
                    request(&service, context, next, vec!["modified.txt".into()]),
                    false,
                    &|| false,
                )
                .unwrap_err();
            assert_eq!(blocked.code, ErrorCode::SecurityBlocked);
            assert_eq!(fs::read(target.join("modified.txt")).unwrap(), b"private");
            assert_eq!(manifests.get_sync_manifest("pair-1").unwrap(), current);
            assert_eq!(manifests.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert!(directory.join("manifest-recovery.json").exists());
            assert!(super::super::sync_lock::acquire(&[&target]).is_ok());
        }
    }

    #[test]
    fn rollback_retains_original_backup_and_refuses_unsafe_destination() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let backup = root.join("backup");
        let target = root.join("target");
        fs::write(&backup, b"original").unwrap();
        fs::write(&target, b"applied").unwrap();
        let journal = [JournalEntry::Replaced {
            target: target.clone(),
            backup: backup.clone(),
            before: hash_file(&backup).unwrap(),
            applied: hash_file(&target).unwrap(),
        }];
        assert!(rollback(&journal));
        assert_eq!(fs::read(&target).unwrap(), b"original");
        assert_eq!(fs::read(&backup).unwrap(), b"original");
        assert!(rollback(&journal));
        fs::remove_file(&target).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(!rollback(&journal));
        assert!(target.is_dir());
        assert_eq!(fs::read(&backup).unwrap(), b"original");
    }

    #[test]
    fn rollback_preserves_external_changes_and_rejects_corrupt_backup() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let backup = root.join("backup");
        let target = root.join("target");
        fs::write(&backup, b"original").unwrap();
        let before = hash_file(&backup).unwrap();
        let applied = blake3::hash(b"applied").to_hex().to_string();
        fs::write(&target, b"external edit").unwrap();
        let replaced = [JournalEntry::Replaced {
            target: target.clone(),
            backup: backup.clone(),
            before: before.clone(),
            applied: applied.clone(),
        }];
        assert!(!rollback(&replaced));
        assert!(!rollback(&[JournalEntry::Created {
            target: target.clone(),
            applied
        }]));
        assert!(!rollback(&[JournalEntry::Deleted {
            target: target.clone(),
            backup: backup.clone(),
            before
        }]));
        assert_eq!(fs::read(&target).unwrap(), b"external edit");
        assert_eq!(fs::read(&backup).unwrap(), b"original");
        fs::write(&target, b"applied").unwrap();
        fs::write(&backup, b"corrupt").unwrap();
        assert!(!rollback(&replaced));
        assert_eq!(fs::read(&target).unwrap(), b"applied");
    }

    #[test]
    fn missing_backup_does_not_delete_current_target() {
        let temp = TempDir::new().unwrap();
        let target = temp.path().join("target");
        fs::write(&target, b"preserve current evidence").unwrap();
        assert!(restore_backup_copy(&temp.path().join("missing"), &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"preserve current evidence");
    }

    #[test]
    fn staged_copy_cancels_between_chunks_and_keeps_source() {
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("staged");
        fs::write(&source, vec![42; COPY_BUFFER_SIZE * 4]).unwrap();
        let checks = std::cell::Cell::new(0);
        let failure = stream_copy_hash(&source, &target, &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 2
        })
        .unwrap_err();
        assert_eq!(failure.kind(), io::ErrorKind::Interrupted);
        assert_eq!(
            fs::metadata(&source).unwrap().len(),
            (COPY_BUFFER_SIZE * 4) as u64
        );
        assert!(target.exists());
    }

    #[cfg(unix)]
    #[test]
    fn staged_copy_preserves_mode_and_rejects_source_symlink() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("staged");
        fs::write(&source, b"script").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
        stream_copy_hash(&source, &target, &|| false).unwrap();
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o755
        );
        let link = temp.path().join("link");
        symlink(&source, &link).unwrap();
        let rejected = temp.path().join("rejected");
        assert!(stream_copy_hash(&link, &rejected, &|| false).is_err());
        assert!(!rejected.exists());
    }

    #[cfg(unix)]
    #[test]
    fn changes_during_snapshot_abort_before_sync_mutation() {
        struct EditingSnapshot {
            path: PathBuf,
        }
        impl PreSyncSnapshot for EditingSnapshot {
            fn save_pre_sync(&self, _: &Path, _: &str) -> Result<(), ApiError> {
                fs::write(&self.path, b"external edit during snapshot").unwrap();
                Ok(())
            }
        }
        for edit_source in [false, true] {
            let (_temp, source, target, context, plan) = setup();
            let adapter = EditingSnapshot {
                path: if edit_source {
                    source.join("modified.txt")
                } else {
                    target.join("modified.txt")
                },
            };
            let manifests = MemoryManifest::default();
            let confirmations = ConfirmationStore::default();
            let service =
                SyncApplyService::new(&manifests, &confirmations, &adapter, &NoopApplyAudit);
            let failure = service
                .apply(
                    request(&service, context, plan, vec!["modified.txt".into()]),
                    true,
                    &|| false,
                )
                .unwrap_err();
            assert_eq!(failure.code, ErrorCode::Conflict);
            let expected: &[u8] = if edit_source {
                b"git old"
            } else {
                b"external edit during snapshot"
            };
            assert_eq!(fs::read(target.join("modified.txt")).unwrap(), expected);
            assert!(manifests.0.lock().unwrap().is_none());
            assert!(super::super::sync_recovery::inspect(&target)
                .unwrap()
                .is_empty());
        }
    }

    #[cfg(unix)]
    #[test]
    fn real_snapshot_preserves_destination_before_apply() {
        let (temp, _source, target, context, plan) = setup();
        let storage = temp.path().canonicalize().unwrap().join("snapshots");
        fs::create_dir(&storage).unwrap();
        let snapshot = super::super::pre_sync_snapshot::DiskSnapshot {
            storage_root: storage.clone(),
        };
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service = SyncApplyService::new(&manifests, &confirmations, &snapshot, &NoopApplyAudit);
        service
            .apply(
                request(&service, context, plan, vec!["modified.txt".into()]),
                true,
                &|| false,
            )
            .unwrap();
        let saved = fs::read_dir(&storage)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::read(saved.join("files/modified.txt")).unwrap(),
            b"git old"
        );
        assert!(saved.join("verified.json").is_file());
        assert_eq!(fs::read(target.join("modified.txt")).unwrap(), b"private");
    }

    #[cfg(unix)]
    #[test]
    fn requested_snapshot_cannot_succeed_through_noop_provider() {
        let (_temp, _source, target, context, plan) = setup();
        let original = fs::read(target.join("modified.txt")).unwrap();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let failure = service
            .apply(
                request(&service, context, plan, vec!["modified.txt".into()]),
                true,
                &|| false,
            )
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::SecurityBlocked);
        assert_eq!(fs::read(target.join("modified.txt")).unwrap(), original);
        assert!(manifests.0.lock().unwrap().is_none());
        assert!(super::super::sync_recovery::inspect(&target)
            .unwrap()
            .is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn applies_selected_files_with_metacharacters_and_never_deletes_by_default() {
        let (_temp, _source, target, context, plan) = setup();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let selected = vec![
            "safe ; $(name).txt".into(),
            "modified.txt".into(),
            "target-only.txt".into(),
        ];
        let result = service
            .apply(request(&service, context, plan, selected), false, &|| false)
            .unwrap();
        assert_eq!(result.copied, 2);
        assert_eq!(result.deleted, 0);
        assert_eq!(fs::read(target.join("modified.txt")).unwrap(), b"private");
        assert!(target.join("target-only.txt").exists());
        assert!(!result.committed && !result.pushed);
        assert_eq!(manifests.0.lock().unwrap().as_ref().unwrap().version, 1);
        let records = super::super::sync_recovery::inspect(&target).unwrap();
        assert_eq!(records.len(), 1);
        let evidence: serde_json::Value = serde_json::from_slice(
            &fs::read(records[0].directory.join("manifest-recovery.json")).unwrap(),
        )
        .unwrap();
        assert!(evidence["before"].is_null());
        assert_eq!(evidence["automaticReplayAllowed"], false);
        assert_eq!(
            evidence["afterCandidate"],
            serde_json::to_value(manifests.0.lock().unwrap().as_ref().unwrap()).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn manifest_original_evidence_exists_before_any_target_mutation() {
        let (_temp, _source, target, context, plan) = setup();
        let original = fs::read(target.join("modified.txt")).unwrap();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let req = request(&service, context, plan, vec!["modified.txt".into()]);
        let observed = std::cell::Cell::new(false);
        let result = service.apply(req, false, &|| {
            let records = super::super::sync_recovery::inspect(&target).unwrap();
            if let Some(record) = records.first() {
                let evidence: serde_json::Value = serde_json::from_slice(
                    &fs::read(record.directory.join("manifest-recovery.json")).unwrap(),
                )
                .unwrap();
                assert!(evidence["before"].is_null());
                assert!(evidence["afterCandidate"].is_null());
                assert_eq!(fs::read(target.join("modified.txt")).unwrap(), original);
                observed.set(true);
                return true;
            }
            false
        });
        assert!(result.is_err());
        assert!(observed.get());
        assert!(manifests.0.lock().unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn sensitive_env_is_never_selectable_but_does_not_block_safe_files() {
        let (_temp, source, target, context, _plan) = setup();
        fs::write(source.join(".env"), b"TOKEN=test-only").unwrap();
        let plan = create_bound_sync_plan(&context, None, true).unwrap();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let selected = vec!["safe ; $(name).txt".into()];
        let result = service
            .apply(
                request(&service, context.clone(), plan.clone(), selected),
                false,
                &|| false,
            )
            .unwrap();
        assert_eq!(result.copied, 1);
        assert!(!target.join(".env").exists());

        let failure = service
            .issue_confirmation(
                "task-2",
                &plan,
                &context,
                &[".env".into()],
                &BTreeMap::new(),
                ApplyDeletePolicy::Never,
                false,
                false,
            )
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::SecurityBlocked);
    }

    #[cfg(unix)]
    #[test]
    fn active_review_scope_blocks_apply_without_target_or_manifest_changes() {
        let (_temp, _source, target, context, plan) = setup();
        let original = fs::read(target.join("modified.txt")).unwrap();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let request = request(&service, context, plan, vec!["modified.txt".into()]);
        let _review_lease = super::super::sync_lock::acquire(&[&target]).unwrap();
        let failure = service.apply(request, false, &|| false).unwrap_err();
        assert_eq!(failure.code, ErrorCode::Conflict);
        assert_eq!(fs::read(target.join("modified.txt")).unwrap(), original);
        assert!(manifests.0.lock().unwrap().is_none());
        assert!(super::super::sync_recovery::inspect(&target)
            .unwrap()
            .is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn unfinished_recovery_blocks_new_apply_before_target_mutation() {
        let (_temp, _source, target, context, plan) = setup();
        let original = fs::read(target.join("modified.txt")).unwrap();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let request = request(&service, context, plan, vec!["modified.txt".into()]);
        let pending = StagingArea::create(&target).unwrap();
        pending
            .record_status("files_applied_manifest_pending", "previous-task", "pair")
            .unwrap();
        let retained = pending.root.clone();
        drop(pending);
        let failure = service.apply(request, false, &|| false).unwrap_err();
        assert_eq!(failure.code, ErrorCode::SecurityBlocked);
        assert_eq!(fs::read(target.join("modified.txt")).unwrap(), original);
        assert!(manifests.0.lock().unwrap().is_none());
        assert!(retained.join("status.json").exists());
    }

    #[test]
    fn target_change_after_confirmation_aborts_without_overwrite() {
        let (_temp, _source, target, context, plan) = setup();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let request = request(&service, context, plan, vec!["modified.txt".into()]);
        fs::write(target.join("modified.txt"), b"changed after confirm").unwrap();
        let failure = service.apply(request, false, &|| false).unwrap_err();
        assert_eq!(failure.code, ErrorCode::Conflict);
        assert_eq!(
            fs::read(target.join("modified.txt")).unwrap(),
            b"changed after confirm"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_before_write_preserves_target() {
        let (_temp, _source, target, context, plan) = setup();
        let original = fs::read(target.join("modified.txt")).unwrap();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let failure = service
            .apply(
                request(&service, context, plan, vec!["modified.txt".into()]),
                false,
                &|| true,
            )
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::ProcessCancelled);
        assert_eq!(fs::read(target.join("modified.txt")).unwrap(), original);
    }

    #[cfg(unix)]
    #[test]
    fn interruption_after_first_replacement_rolls_back_original_hashes() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (_temp, _source, target, context, plan) = setup();
        let original_modified = hash_file(&target.join("modified.txt")).unwrap();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let request = request(
            &service,
            context,
            plan,
            vec!["modified.txt".into(), "safe ; $(name).txt".into()],
        );
        let calls = AtomicUsize::new(0);
        let failure = service
            .apply(request, false, &|| {
                calls.fetch_add(1, Ordering::SeqCst) >= 3
            })
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::ProcessCancelled);
        assert_eq!(
            hash_file(&target.join("modified.txt")).unwrap(),
            original_modified
        );
        assert!(!target.join("safe ; $(name).txt").exists());
    }

    #[cfg(not(unix))]
    #[test]
    fn apply_without_cross_process_lock_preserves_target_and_manifest() {
        let (_temp, _source, target, context, plan) = setup();
        let manifests = MemoryManifest::default();
        let confirmations = ConfirmationStore::default();
        let service =
            SyncApplyService::new(&manifests, &confirmations, &NoopSnapshot, &NoopApplyAudit);
        let input = request(&service, context, plan, vec!["modified.txt".into()]);
        let error = service.apply(input, false, &|| false).unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert_eq!(fs::read(target.join("modified.txt")).unwrap(), b"git old");
        assert!(manifests.get_sync_manifest("pair-1").unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_target_parent_is_blocked() {
        use std::os::unix::fs::symlink;
        let (temp, source, target, context, _plan) = setup();
        fs::create_dir_all(source.join("linked")).unwrap();
        fs::write(source.join("linked/file.txt"), b"safe").unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, target.join("linked")).unwrap();
        let plan = create_bound_sync_plan(&context, None, true).unwrap();
        assert!(plan
            .items
            .iter()
            .any(|item| item.kind == DiffKind::Sensitive));
    }
}
