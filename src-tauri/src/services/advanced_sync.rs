//! Advanced one-to-many and explicitly enabled bidirectional synchronization.
//!
//! Contains experimental apply logic as well as planning. Production composition
//! must block writes until profile, snapshot and durable recovery integration is complete.

use blake3::Hasher;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};

use crate::domain::sync::{SyncManifest, SyncPlan};
use crate::error::{ApiError, ApiWarning, ErrorCode};
use crate::repositories::SyncManifestRepository;
use crate::security::workspace_path::is_link_like;
use crate::services::sync_plan::{create_bound_sync_plan, SyncPlanContext};

const HASH_BUFFER_SIZE: usize = 128 * 1024;
const TEXT_PREVIEW_LIMIT: u64 = 512 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdvancedSyncMode {
    #[default]
    PrivateToGit,
    Bidirectional,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvancedSyncSettings {
    pub advanced_mode_enabled: bool,
    pub mode: AdvancedSyncMode,
    pub propagate_deletes: bool,
    pub mirror_enabled: bool,
}

impl AdvancedSyncSettings {
    pub fn validate(&self) -> Result<(), ApiError> {
        if self.mode == AdvancedSyncMode::Bidirectional && !self.advanced_mode_enabled {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Bidirectional sync requires explicitly enabled advanced mode.",
            ));
        }
        if (self.propagate_deletes || self.mirror_enabled) && !self.advanced_mode_enabled {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Delete propagation and mirror require advanced mode.",
            ));
        }
        if self.mirror_enabled && !self.propagate_deletes {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "Mirror mode requires delete propagation.",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchPlanItem {
    pub pair_id: String,
    pub target_root: String,
    pub git_identity_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<SyncPlan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OneToManyPlan {
    pub source_root: String,
    pub targets: Vec<BatchPlanItem>,
    pub ready: u64,
    pub blocked: u64,
    pub total_added: u64,
    pub total_modified: u64,
    pub total_deleted: u64,
    pub total_sensitive: u64,
    pub total_conflicts: u64,
}

/// Plans every Pair independently. A missing manifest or one unreadable target
/// cannot prevent the other targets from producing confirmable plans. Contexts
/// may select different subpaths of the same logical private project.
pub fn plan_one_to_many<R: SyncManifestRepository>(
    manifests: &R,
    contexts: &[SyncPlanContext],
) -> OneToManyPlan {
    let source_root = contexts
        .first()
        .map(|context| context.source_root.clone())
        .unwrap_or_default();
    let mut result = OneToManyPlan {
        source_root: source_root.clone(),
        ..OneToManyPlan::default()
    };
    for context in contexts {
        let baseline = match manifests.get_sync_manifest(&context.pair_id) {
            Ok(value) => value.map(stored_to_domain),
            Err(error) => {
                push_batch_error(&mut result, context, error.to_api_error());
                continue;
            }
        };
        match create_bound_sync_plan(context, baseline, false) {
            Ok(plan) => {
                result.ready += 1;
                result.total_added += plan.stats.added;
                result.total_modified += plan.stats.modified;
                result.total_deleted += plan.stats.deleted;
                result.total_sensitive += plan.stats.sensitive;
                result.total_conflicts += plan.stats.conflict;
                result.targets.push(BatchPlanItem {
                    pair_id: context.pair_id.clone(),
                    target_root: context.target_root.clone(),
                    git_identity_id: context.git_identity_id.clone(),
                    plan: Some(plan),
                    error: None,
                });
            }
            Err(error) => push_batch_error(
                &mut result,
                context,
                ApiError {
                    code: error.code,
                    message: error.message,
                    retryable: true,
                    details: None,
                },
            ),
        }
    }
    result
}

fn push_batch_error(result: &mut OneToManyPlan, context: &SyncPlanContext, error: ApiError) {
    result.blocked += 1;
    result.targets.push(BatchPlanItem {
        pair_id: context.pair_id.clone(),
        target_root: context.target_root.clone(),
        git_identity_id: context.git_identity_id.clone(),
        plan: None,
        error: Some(error),
    });
}

pub trait PairBatchExecutor {
    type Output;
    fn execute_pair(&self, pair_id: &str) -> Result<Self::Output, ApiError>;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExecutionItem<T> {
    pub pair_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

/// Executes confirmed targets independently and preserves their individual
/// success/failure audit boundary. This intentionally has no all-or-nothing
/// transaction spanning different roots or accounts.
pub fn execute_one_to_many<E: PairBatchExecutor>(
    pair_ids: &[String],
    executor: &E,
) -> Vec<BatchExecutionItem<E::Output>> {
    pair_ids
        .iter()
        .map(|pair_id| match executor.execute_pair(pair_id) {
            Ok(output) => BatchExecutionItem {
                pair_id: pair_id.clone(),
                output: Some(output),
                error: None,
            },
            Err(error) => BatchExecutionItem {
                pair_id: pair_id.clone(),
                output: None,
                error: Some(error),
            },
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BidirectionalChange {
    PrivateOnly,
    GitOnly,
    BothChanged,
    Converged,
    PrivateDeleted,
    GitDeleted,
    BothDeleted,
    Unchanged,
    InitialConflict,
    CaseCollision,
    BlockedInbound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentKind {
    Text,
    Binary,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreeWaySide {
    pub content_hash: Option<String>,
    pub size: Option<u64>,
    pub content_kind: ContentKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreeWayItem {
    pub relative_path: String,
    pub change: BidirectionalChange,
    pub baseline_hash: Option<String>,
    pub private: ThreeWaySide,
    pub git: ThreeWaySide,
    pub requires_resolution: bool,
    pub delete_risk: bool,
    pub inbound_blocked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenameSide {
    Private,
    Git,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameCandidate {
    pub side: RenameSide,
    pub from_path: String,
    pub to_path: String,
    pub content_hash: String,
    pub confidence: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BidirectionalPlan {
    pub pair_id: String,
    pub plan_token: String,
    pub items: Vec<ThreeWayItem>,
    pub renames: Vec<RenameCandidate>,
    pub warnings: Vec<ApiWarning>,
    pub conflicts: u64,
    pub delete_changes: u64,
    pub inbound_blocked: u64,
}

/// Production planner: both directions pass through the same policy engine as
/// ordinary sync. Conservative policy exclusions require Skip in either direction.
pub fn plan_bidirectional_with_policy(
    pair_id: &str,
    private_root: &Path,
    git_root: &Path,
    baseline: Option<&SyncManifest>,
    settings: &AdvancedSyncSettings,
    profile: &crate::repositories::SyncProfile,
) -> Result<BidirectionalPlan, ApiError> {
    use crate::domain::sync::{DiffKind, DiffOptions};
    let options = DiffOptions {
        include_unchanged: true,
        include_rules: profile.include_rules.clone(),
        exclude_rules: profile.exclude_rules.clone(),
        sensitive_rules: profile.sensitive_rules.clone(),
        required_rules: profile.required_rules.clone(),
        preserved_rules: profile.preserved_rules.clone(),
        forbidden_rules: profile.forbidden_rules.clone(),
        ..DiffOptions::default()
    };
    let mut blocked = BTreeMap::new();
    let mut warnings = Vec::new();
    for (source, target) in [(private_root, git_root), (git_root, private_root)] {
        let policy =
            super::diff::plan_directory_diff(source, target, &options).map_err(|error| {
                api_error(error.code, "Advanced safety policy could not be evaluated.")
            })?;
        // Missing baseline is expected here; all other warnings (unreadable or
        // truncated scans, invalid rules, missing required entries) fail closed.
        if policy
            .warnings
            .iter()
            .any(|warning| warning.code != "baseline_missing")
        {
            return Err(api_error(ErrorCode::SecurityBlocked, "Advanced policy evaluation is incomplete. Resolve ordinary diff warnings before proceeding."));
        }
        for item in policy.items {
            if item.reason.as_deref() == Some("required_profile_rule_missing_from_source") {
                return Err(api_error(
                    ErrorCode::SecurityBlocked,
                    "Required profile entries are missing from a sync root.",
                ));
            }
            if matches!(
                item.kind,
                DiffKind::Sensitive | DiffKind::Ignored | DiffKind::Conflict
            ) {
                blocked.insert(
                    item.relative_path,
                    item.reason
                        .unwrap_or_else(|| "Blocked by sync policy".into()),
                );
            }
        }
        warnings.extend(policy.warnings);
    }
    let mut plan = plan_bidirectional(pair_id, private_root, git_root, baseline, settings)?;
    for item in &mut plan.items {
        if let Some(reason) = blocked.get(&item.relative_path) {
            item.change = BidirectionalChange::BlockedInbound;
            item.inbound_blocked = true; // legacy DTO name; blocks BOTH directions
            item.requires_resolution = true;
            item.reason = Some(format!("Blocked in both directions: {reason}"));
        }
    }
    plan.conflicts = plan
        .items
        .iter()
        .filter(|item| item.requires_resolution)
        .count() as u64;
    plan.inbound_blocked = plan
        .items
        .iter()
        .filter(|item| item.inbound_blocked)
        .count() as u64;
    plan.renames = detect_renames(&plan.items);
    plan.warnings.extend(warnings);
    let bytes = serde_json::to_vec(&(
        pair_id,
        profile,
        private_root,
        git_root,
        settings,
        &plan.items,
    ))
    .map_err(|_| {
        api_error(
            ErrorCode::InternalError,
            "Policy binding could not be serialized.",
        )
    })?;
    plan.plan_token = blake3::hash(&bytes).to_hex().to_string();
    Ok(plan)
}

pub fn plan_bidirectional(
    pair_id: &str,
    private_root: &Path,
    git_root: &Path,
    baseline: Option<&SyncManifest>,
    settings: &AdvancedSyncSettings,
) -> Result<BidirectionalPlan, ApiError> {
    settings.validate()?;
    if settings.mode != AdvancedSyncMode::Bidirectional {
        return Err(api_error(
            ErrorCode::InvalidArgument,
            "Bidirectional planning requires bidirectional mode.",
        ));
    }
    validate_roots(private_root, git_root)?;
    let private = scan_tree(private_root)?;
    let git = scan_tree(git_root)?;
    let mut paths = BTreeSet::new();
    paths.extend(private.keys().cloned());
    paths.extend(git.keys().cloned());
    if let Some(baseline) = baseline {
        paths.extend(baseline.entries.keys().cloned());
    }

    let case_collisions = detect_case_collisions(paths.iter());
    let mut items = Vec::new();
    for path in paths {
        // Old manifests may contain internal paths from previous versions.
        if crate::security::sync_boundary::is_internal_sync_path(&path) {
            continue;
        }
        let private_entry = private.get(&path);
        let git_entry = git.get(&path);
        let baseline_hash = baseline
            .and_then(|value| value.entries.get(&path))
            .and_then(baseline_entry_hash);
        let mut change = if case_collisions.contains(&path) {
            BidirectionalChange::CaseCollision
        } else {
            classify_three_way(
                private_entry.map(|entry| entry.hash.as_str()),
                git_entry.map(|entry| entry.hash.as_str()),
                baseline_hash.as_deref(),
                baseline.is_some(),
            )
        };
        let inbound = matches!(
            change,
            BidirectionalChange::GitOnly | BidirectionalChange::PrivateDeleted
        );
        let inbound_blocked = inbound && blocked_inbound_path(&path);
        if inbound_blocked {
            change = BidirectionalChange::BlockedInbound;
        }
        let delete_risk = matches!(
            change,
            BidirectionalChange::PrivateDeleted
                | BidirectionalChange::GitDeleted
                | BidirectionalChange::BothDeleted
        );
        let requires_resolution = matches!(
            change,
            BidirectionalChange::BothChanged
                | BidirectionalChange::InitialConflict
                | BidirectionalChange::CaseCollision
                | BidirectionalChange::BlockedInbound
        ) || (delete_risk && !settings.propagate_deletes);
        let reason = match change {
            BidirectionalChange::BlockedInbound => Some(
                "Git metadata or sensitive content is never copied into the private workspace"
                    .to_owned(),
            ),
            BidirectionalChange::BothChanged => {
                Some("Private and Git changed differently from the baseline".to_owned())
            }
            BidirectionalChange::InitialConflict => {
                Some("No three-way baseline exists for differing content".to_owned())
            }
            BidirectionalChange::CaseCollision => Some(
                "Paths differ only by case and are unsafe across supported filesystems".to_owned(),
            ),
            _ if delete_risk && !settings.propagate_deletes => Some(
                "Delete propagation is disabled and requires explicit high-risk enablement"
                    .to_owned(),
            ),
            _ => None,
        };
        items.push(ThreeWayItem {
            relative_path: path,
            change,
            baseline_hash,
            private: side(private_entry),
            git: side(git_entry),
            requires_resolution,
            delete_risk,
            inbound_blocked,
            reason,
        });
    }
    let renames = detect_renames(&items);
    let warnings = vec![ApiWarning {
        code: "rename_detection_exact_hash_only".to_owned(),
        message: "Rename suggestions require one unique deleted path and one unique added path with the same full-content hash. Copies can still be misidentified; users must confirm every rename.".to_owned(),
        details: None,
    }];
    let plan_token = bidirectional_plan_hash(pair_id, settings, &items, &renames);
    Ok(BidirectionalPlan {
        pair_id: pair_id.to_owned(),
        conflicts: items.iter().filter(|item| item.requires_resolution).count() as u64,
        delete_changes: items.iter().filter(|item| item.delete_risk).count() as u64,
        inbound_blocked: items.iter().filter(|item| item.inbound_blocked).count() as u64,
        plan_token,
        items,
        renames,
        warnings,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdvancedConflictResolution {
    Skip,
    UsePrivate,
    KeepGit,
    ManualMerge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictDecision {
    pub relative_path: String,
    pub resolution: AdvancedConflictResolution,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_content: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedConflict {
    pub relative_path: String,
    pub resolution: AdvancedConflictResolution,
    pub resolved_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolutionSet {
    pub source_plan_token: String,
    pub resolution_token: String,
    pub resolutions: Vec<ResolvedConflict>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvancedApplyRequest {
    pub plan: BidirectionalPlan,
    pub settings: AdvancedSyncSettings,
    pub resolution: ResolutionSet,
    pub decisions: Vec<ConflictDecision>,
    pub confirmation_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvancedApplyResult {
    pub plan_token: String,
    pub resolution_token: String,
    pub copied_to_private: u64,
    pub copied_to_git: u64,
    pub deleted_from_private: u64,
    pub deleted_from_git: u64,
    pub skipped: u64,
    pub rollback_performed: bool,
    pub manifest_version: Option<u64>,
}

pub fn advanced_confirmation_bytes(
    plan_token: &str,
    resolution_token: &str,
    settings: &AdvancedSyncSettings,
) -> Result<Vec<u8>, ApiError> {
    serde_json::to_vec(&("advanced_sync", plan_token, resolution_token, settings)).map_err(|_| {
        api_error(
            ErrorCode::InternalError,
            "Advanced confirmation could not be bound.",
        )
    })
}

/// Validates every conflict decision and hashes the chosen result. Any manual
/// edit or changed decision creates a different token, invalidating an older
/// confirmation that was bound to the previous resolution token.
pub fn resolve_conflicts(
    plan: &BidirectionalPlan,
    decisions: &[ConflictDecision],
) -> Result<ResolutionSet, ApiError> {
    let by_path = decisions
        .iter()
        .map(|decision| (decision.relative_path.as_str(), decision))
        .collect::<BTreeMap<_, _>>();
    let mut resolutions = Vec::new();
    for item in plan.items.iter().filter(|item| item.requires_resolution) {
        let decision = by_path.get(item.relative_path.as_str()).ok_or_else(|| {
            api_error(
                ErrorCode::Conflict,
                "Every conflict requires an explicit user decision.",
            )
        })?;
        if item.inbound_blocked && decision.resolution != AdvancedConflictResolution::Skip {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Policy-blocked content must be skipped in both directions.",
            ));
        }
        let resolved_hash = match decision.resolution {
            AdvancedConflictResolution::Skip => None,
            AdvancedConflictResolution::UsePrivate => item.private.content_hash.clone(),
            AdvancedConflictResolution::KeepGit => item.git.content_hash.clone(),
            AdvancedConflictResolution::ManualMerge => {
                if item.private.content_kind != ContentKind::Text
                    || item.git.content_kind != ContentKind::Text
                {
                    return Err(api_error(
                        ErrorCode::Conflict,
                        "Binary conflicts cannot use manual text merge.",
                    ));
                }
                let content = decision.manual_content.as_deref().ok_or_else(|| {
                    api_error(
                        ErrorCode::InvalidArgument,
                        "Manual merge requires resolved text content.",
                    )
                })?;
                Some(blake3::hash(content).to_hex().to_string())
            }
        };
        resolutions.push(ResolvedConflict {
            relative_path: item.relative_path.clone(),
            resolution: decision.resolution,
            resolved_hash,
        });
    }
    let resolution_token = resolution_hash(&plan.plan_token, &resolutions);
    Ok(ResolutionSet {
        source_plan_token: plan.plan_token.clone(),
        resolution_token,
        resolutions,
    })
}

#[derive(Debug, Clone)]
struct TreeEntry {
    hash: String,
    size: u64,
    content_kind: ContentKind,
}

/// Applies a reviewed three-way plan. Callers must consume a single-use
/// confirmation bound to both tokens before invoking this function.
pub fn apply_bidirectional(
    private_root: &Path,
    git_root: &Path,
    request: &AdvancedApplyRequest,
) -> Result<AdvancedApplyResult, ApiError> {
    request.settings.validate()?;
    if request.resolution.source_plan_token != request.plan.plan_token {
        return Err(api_error(
            ErrorCode::Conflict,
            "Resolution does not match the plan.",
        ));
    }
    let verified = resolve_conflicts(&request.plan, &request.decisions)?;
    if verified != request.resolution {
        return Err(api_error(
            ErrorCode::Conflict,
            "Resolution changed after confirmation.",
        ));
    }
    validate_roots(private_root, git_root)?;
    let current_private = scan_tree(private_root)?;
    let current_git = scan_tree(git_root)?;
    for item in &request.plan.items {
        if current_private
            .get(&item.relative_path)
            .map(|entry| entry.hash.as_str())
            != item.private.content_hash.as_deref()
            || current_git
                .get(&item.relative_path)
                .map(|entry| entry.hash.as_str())
                != item.git.content_hash.as_deref()
        {
            return Err(api_error(
                ErrorCode::Conflict,
                "Files changed after advanced preview.",
            ));
        }
    }
    let decisions = request
        .decisions
        .iter()
        .map(|d| (d.relative_path.as_str(), d))
        .collect::<BTreeMap<_, _>>();
    let mut result = AdvancedApplyResult {
        plan_token: request.plan.plan_token.clone(),
        resolution_token: request.resolution.resolution_token.clone(),
        copied_to_private: 0,
        copied_to_git: 0,
        deleted_from_private: 0,
        deleted_from_git: 0,
        skipped: 0,
        rollback_performed: false,
        manifest_version: None,
    };
    // Defense in depth even for non-IPC callers: protected paths must never
    // be copied, merged or deleted in either direction. Validate before writes.
    for item in &request.plan.items {
        if blocked_inbound_path(&item.relative_path)
            && !matches!(
                item.change,
                BidirectionalChange::Unchanged | BidirectionalChange::BothDeleted
            )
            && decisions
                .get(item.relative_path.as_str())
                .is_none_or(|decision| decision.resolution != AdvancedConflictResolution::Skip)
        {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Protected content cannot be modified by advanced sync.",
            ));
        }
    }
    let mut journal = BTreeMap::<PathBuf, Option<Vec<u8>>>::new();
    for item in &request.plan.items {
        let decision = decisions.get(item.relative_path.as_str()).copied();
        if decision.is_some_and(|decision| decision.resolution == AdvancedConflictResolution::Skip)
        {
            result.skipped += 1;
            continue;
        }
        let operation = match (item.change, decision.map(|d| d.resolution)) {
            (BidirectionalChange::PrivateOnly, _) => copy_safe(
                private_root,
                git_root,
                &item.relative_path,
                None,
                &mut journal,
            )
            .map(|()| result.copied_to_git += 1),
            (BidirectionalChange::GitOnly, _) if !item.inbound_blocked => copy_safe(
                git_root,
                private_root,
                &item.relative_path,
                None,
                &mut journal,
            )
            .map(|()| result.copied_to_private += 1),
            (BidirectionalChange::GitDeleted, _) if request.settings.propagate_deletes => {
                delete_safe(private_root, &item.relative_path, &mut journal)
                    .map(|()| result.deleted_from_private += 1)
            }
            (BidirectionalChange::PrivateDeleted, _) if request.settings.propagate_deletes => {
                delete_safe(git_root, &item.relative_path, &mut journal)
                    .map(|()| result.deleted_from_git += 1)
            }
            (_, Some(AdvancedConflictResolution::UsePrivate)) => copy_safe(
                private_root,
                git_root,
                &item.relative_path,
                None,
                &mut journal,
            )
            .map(|()| result.copied_to_git += 1),
            (_, Some(AdvancedConflictResolution::KeepGit)) if !item.inbound_blocked => copy_safe(
                git_root,
                private_root,
                &item.relative_path,
                None,
                &mut journal,
            )
            .map(|()| result.copied_to_private += 1),
            (_, Some(AdvancedConflictResolution::ManualMerge)) => {
                let content = decision
                    .and_then(|d| d.manual_content.as_deref())
                    .ok_or_else(|| {
                        api_error(
                            ErrorCode::InvalidArgument,
                            "Manual merge content is missing.",
                        )
                    });
                content.and_then(|content| {
                    copy_safe(
                        private_root,
                        private_root,
                        &item.relative_path,
                        Some(content),
                        &mut journal,
                    )?;
                    copy_safe(
                        git_root,
                        git_root,
                        &item.relative_path,
                        Some(content),
                        &mut journal,
                    )?;
                    result.copied_to_private += 1;
                    result.copied_to_git += 1;
                    Ok(())
                })
            }
            _ => {
                result.skipped += 1;
                Ok(())
            }
        };
        if let Err(mut error) = operation {
            let restored = rollback_journal(&journal);
            error.details.get_or_insert_with(BTreeMap::new).insert(
                "rollbackPerformed".to_owned(),
                serde_json::Value::Bool(restored),
            );
            return Err(error);
        }
    }
    Ok(result)
}

fn copy_safe(
    from_root: &Path,
    to_root: &Path,
    relative: &str,
    content: Option<&[u8]>,
    journal: &mut BTreeMap<PathBuf, Option<Vec<u8>>>,
) -> Result<(), ApiError> {
    let from = from_root.join(relative);
    let to = to_root.join(relative);
    let parent = to
        .parent()
        .ok_or_else(|| api_error(ErrorCode::PathInvalid, "Target path has no parent."))?;
    fs::create_dir_all(parent)
        .map_err(|_| api_error(ErrorCode::IoError, "Target parent could not be created."))?;
    verify_write_parent(to_root, parent)?;
    if fs::symlink_metadata(&to).is_ok_and(|metadata| is_link_like(&metadata)) {
        return Err(api_error(
            ErrorCode::SecurityBlocked,
            "A link appeared at the advanced sync destination.",
        ));
    }
    if !journal.contains_key(&to) {
        let previous = super::safe_write::read_previous(&to)
            .map_err(|_| api_error(ErrorCode::IoError, "Destination backup could not be read."))?;
        journal.insert(to.clone(), previous);
    }
    let bytes = match content {
        Some(value) => value.to_vec(),
        None => fs::read(&from)
            .map_err(|_| api_error(ErrorCode::Conflict, "Reviewed source file is unavailable."))?,
    };
    super::safe_write::atomic_write(&to, &bytes).map_err(|_| {
        api_error(
            ErrorCode::IoError,
            "Advanced output could not be installed.",
        )
    })
}

fn delete_safe(
    root: &Path,
    relative: &str,
    journal: &mut BTreeMap<PathBuf, Option<Vec<u8>>>,
) -> Result<(), ApiError> {
    let path = root.join(relative);
    let parent = path
        .parent()
        .ok_or_else(|| api_error(ErrorCode::PathInvalid, "Delete path has no parent."))?;
    verify_write_parent(root, parent)?;
    if let Ok(metadata) = fs::symlink_metadata(&path) {
        if is_link_like(&metadata) || !metadata.is_file() {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Confirmed delete encountered an unsafe file type.",
            ));
        }
        if !journal.contains_key(&path) {
            let previous = super::safe_write::read_previous(&path)
                .map_err(|_| api_error(ErrorCode::IoError, "Delete backup could not be read."))?;
            journal.insert(path.clone(), previous);
        }
        fs::remove_file(path)
            .map_err(|_| api_error(ErrorCode::IoError, "Confirmed delete failed."))?;
    }
    Ok(())
}

fn rollback_journal(journal: &BTreeMap<PathBuf, Option<Vec<u8>>>) -> bool {
    let mut restored = true;
    for (path, previous) in journal.iter().rev() {
        let result = match previous {
            Some(bytes) => super::safe_write::atomic_write(path, bytes),
            None => match fs::remove_file(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            },
        };
        restored &= result.is_ok();
    }
    restored
}

fn verify_write_parent(root: &Path, parent: &Path) -> Result<(), ApiError> {
    let canonical_root = canonical_root(root)?;
    let canonical_parent = fs::canonicalize(parent)
        .map_err(|_| api_error(ErrorCode::SecurityBlocked, "Write parent is unsafe."))?;
    if canonical_parent == canonical_root || canonical_parent.starts_with(&canonical_root) {
        Ok(())
    } else {
        Err(api_error(
            ErrorCode::SecurityBlocked,
            "A write parent escaped its sync root.",
        ))
    }
}

fn scan_tree(root: &Path) -> Result<BTreeMap<String, TreeEntry>, ApiError> {
    let mut output = BTreeMap::new();
    scan_directory(root, root, &mut output)?;
    Ok(output)
}

fn scan_directory(
    root: &Path,
    current: &Path,
    output: &mut BTreeMap<String, TreeEntry>,
) -> Result<(), ApiError> {
    let entries = fs::read_dir(current)
        .map_err(|_| api_error(ErrorCode::IoError, "A sync directory could not be read."))?;
    for entry in entries {
        let entry = entry
            .map_err(|_| api_error(ErrorCode::IoError, "A directory entry could not be read."))?;
        let path = entry.path();
        let relative = safe_relative(root, &path)?;
        if crate::security::sync_boundary::is_internal_sync_path(&relative) {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)
            .map_err(|_| api_error(ErrorCode::IoError, "File metadata could not be read."))?;
        if is_link_like(&metadata) {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Links and junctions are not allowed in bidirectional sync roots.",
            ));
        }
        if metadata.is_dir() {
            scan_directory(root, &path, output)?;
        } else if metadata.is_file() {
            let relative = safe_relative(root, &path)?;
            let (hash, content_kind) = hash_and_kind(&path, metadata.len())
                .map_err(|_| api_error(ErrorCode::IoError, "A sync file could not be hashed."))?;
            output.insert(
                relative,
                TreeEntry {
                    hash,
                    size: metadata.len(),
                    content_kind,
                },
            );
        }
    }
    Ok(())
}

fn hash_and_kind(path: &Path, size: u64) -> io::Result<(String, ContentKind)> {
    let mut reader = BufReader::with_capacity(HASH_BUFFER_SIZE, File::open(path)?);
    let mut hasher = Hasher::new();
    let mut binary = false;
    let mut inspected = 0_u64;
    let mut buffer = [0_u8; HASH_BUFFER_SIZE];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        if inspected < TEXT_PREVIEW_LIMIT {
            let inspect = read.min((TEXT_PREVIEW_LIMIT - inspected) as usize);
            binary |= buffer[..inspect].contains(&0);
            inspected += inspect as u64;
        }
    }
    let kind = if binary || size > TEXT_PREVIEW_LIMIT {
        ContentKind::Binary
    } else {
        ContentKind::Text
    };
    Ok((hasher.finalize().to_hex().to_string(), kind))
}

fn safe_relative(root: &Path, path: &Path) -> Result<String, ApiError> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| api_error(ErrorCode::SecurityBlocked, "A path escaped its sync root."))?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(value) => parts.push(value.to_string_lossy().into_owned()),
            _ => {
                return Err(api_error(
                    ErrorCode::SecurityBlocked,
                    "An unsafe relative path was rejected.",
                ))
            }
        }
    }
    if parts.is_empty() {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "An empty path was rejected.",
        ));
    }
    Ok(parts.join("/"))
}

fn validate_roots(private_root: &Path, git_root: &Path) -> Result<(), ApiError> {
    let private = canonical_root(private_root)?;
    let git = canonical_root(git_root)?;
    if private == git || private.starts_with(&git) || git.starts_with(&private) {
        return Err(api_error(
            ErrorCode::SecurityBlocked,
            "Private and Git roots must be distinct and non-nested.",
        ));
    }
    Ok(())
}

fn canonical_root(path: &Path) -> Result<PathBuf, ApiError> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "A sync root must be an existing absolute directory.",
        ));
    }
    fs::canonicalize(path)
        .map_err(|_| api_error(ErrorCode::SecurityBlocked, "A sync root is unsafe."))
}

fn baseline_entry_hash(entry: &crate::domain::sync::ManifestEntry) -> Option<String> {
    entry.content_hash.clone().or_else(|| {
        (entry.source_hash == entry.target_hash)
            .then(|| entry.source_hash.clone())
            .flatten()
    })
}

fn classify_three_way(
    private: Option<&str>,
    git: Option<&str>,
    baseline: Option<&str>,
    has_baseline: bool,
) -> BidirectionalChange {
    match (private, git, baseline, has_baseline) {
        (None, None, _, _) => BidirectionalChange::BothDeleted,
        (Some(left), Some(right), _, _) if left == right => {
            if baseline == Some(left) {
                BidirectionalChange::Unchanged
            } else {
                BidirectionalChange::Converged
            }
        }
        (Some(_), Some(_), None, false) => BidirectionalChange::InitialConflict,
        (Some(left), Some(_), Some(base), _) if left == base => BidirectionalChange::GitOnly,
        (Some(_), Some(right), Some(base), _) if right == base => BidirectionalChange::PrivateOnly,
        (Some(_), Some(_), _, _) => BidirectionalChange::BothChanged,
        (None, Some(right), Some(base), _) if right == base => BidirectionalChange::PrivateDeleted,
        (Some(left), None, Some(base), _) if left == base => BidirectionalChange::GitDeleted,
        (None, Some(_), Some(_), _) | (Some(_), None, Some(_), _) => {
            BidirectionalChange::BothChanged
        }
        (None, Some(_), None, _) => BidirectionalChange::GitOnly,
        (Some(_), None, None, _) => BidirectionalChange::PrivateOnly,
    }
}

fn side(entry: Option<&TreeEntry>) -> ThreeWaySide {
    ThreeWaySide {
        content_hash: entry.map(|value| value.hash.clone()),
        size: entry.map(|value| value.size),
        content_kind: entry.map_or(ContentKind::Missing, |value| value.content_kind),
    }
}

fn blocked_inbound_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let file = normalized.rsplit('/').next().unwrap_or(&normalized);
    crate::security::sync_boundary::is_internal_sync_path(path)
        || normalized.starts_with(".git/")
        || normalized.contains("/.git/")
        || file == ".env"
        || file.starts_with(".env.")
        || file.ends_with(".pem")
        || file.ends_with(".key")
        || matches!(
            file,
            "id_rsa" | "id_ed25519" | "credentials" | "credentials.json"
        )
}

fn detect_case_collisions<'a>(paths: impl Iterator<Item = &'a String>) -> BTreeSet<String> {
    let mut grouped: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in paths {
        grouped
            .entry(path.to_lowercase())
            .or_default()
            .insert(path.clone());
    }
    grouped
        .into_values()
        .filter(|values| values.len() > 1)
        .flatten()
        .collect()
}

fn detect_renames(items: &[ThreeWayItem]) -> Vec<RenameCandidate> {
    let mut output = Vec::new();
    detect_side_renames(items, RenameSide::Private, &mut output);
    detect_side_renames(items, RenameSide::Git, &mut output);
    output
}

fn detect_side_renames(
    items: &[ThreeWayItem],
    side_name: RenameSide,
    output: &mut Vec<RenameCandidate>,
) {
    let mut deleted: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut added: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for item in items {
        let side = match side_name {
            RenameSide::Private => &item.private,
            RenameSide::Git => &item.git,
        };
        if side.content_hash.is_none() {
            if let Some(hash) = item.baseline_hash.as_deref() {
                deleted.entry(hash).or_default().push(&item.relative_path);
            }
        } else if item.baseline_hash.is_none() {
            added
                .entry(side.content_hash.as_deref().expect("checked"))
                .or_default()
                .push(&item.relative_path);
        }
    }
    for (hash, from) in deleted {
        let Some(to) = added.get(hash) else { continue };
        if from.len() == 1 && to.len() == 1 {
            output.push(RenameCandidate {
                side: side_name,
                from_path: from[0].to_owned(),
                to_path: to[0].to_string(),
                content_hash: hash.to_owned(),
                confidence: "exact_hash_unique_candidate".to_owned(),
            });
        }
    }
}

fn bidirectional_plan_hash(
    pair_id: &str,
    settings: &AdvancedSyncSettings,
    items: &[ThreeWayItem],
    renames: &[RenameCandidate],
) -> String {
    let payload = serde_json::to_vec(&(pair_id, settings, items, renames)).unwrap_or_default();
    blake3::hash(&payload).to_hex().to_string()
}

fn resolution_hash(plan_token: &str, resolutions: &[ResolvedConflict]) -> String {
    let payload = serde_json::to_vec(&(plan_token, resolutions)).unwrap_or_default();
    blake3::hash(&payload).to_hex().to_string()
}

pub fn stored_to_domain(stored: crate::repositories::StoredSyncManifest) -> SyncManifest {
    SyncManifest {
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

fn api_error(code: ErrorCode, message: &str) -> ApiError {
    ApiError {
        code,
        message: message.to_owned(),
        retryable: false,
        details: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sync::ManifestEntry;
    use crate::repositories::{RepositoryResult, StoredSyncManifest};
    use std::sync::Mutex;
    use tempfile::TempDir;

    #[derive(Default)]
    struct MemoryManifests(Mutex<BTreeMap<String, StoredSyncManifest>>);
    impl SyncManifestRepository for MemoryManifests {
        fn compare_and_save_sync_manifest(
            &self,
            expected: Option<&StoredSyncManifest>,
            manifest: &StoredSyncManifest,
        ) -> RepositoryResult<bool> {
            let mut state = self.0.lock().unwrap();
            if state.get(&manifest.pair_id) != expected {
                return Ok(false);
            }
            state.insert(manifest.pair_id.clone(), manifest.clone());
            Ok(true)
        }
        fn get_sync_manifest(&self, pair_id: &str) -> RepositoryResult<Option<StoredSyncManifest>> {
            Ok(self.0.lock().unwrap().get(pair_id).cloned())
        }
        fn save_sync_manifest(&self, manifest: &StoredSyncManifest) -> RepositoryResult<()> {
            self.0
                .lock()
                .unwrap()
                .insert(manifest.pair_id.clone(), manifest.clone());
            Ok(())
        }
    }

    fn roots() -> (TempDir, PathBuf, PathBuf) {
        let temp = TempDir::new().unwrap();
        let private = temp.path().join("private");
        let git = temp.path().join("git");
        fs::create_dir_all(&private).unwrap();
        fs::create_dir_all(&git).unwrap();
        (temp, private, git)
    }

    fn advanced() -> AdvancedSyncSettings {
        AdvancedSyncSettings {
            advanced_mode_enabled: true,
            mode: AdvancedSyncMode::Bidirectional,
            propagate_deletes: false,
            mirror_enabled: false,
        }
    }

    fn baseline(path: &str, content: &[u8]) -> SyncManifest {
        let hash = blake3::hash(content).to_hex().to_string();
        SyncManifest {
            entries: BTreeMap::from([(
                path.to_owned(),
                ManifestEntry {
                    relative_path: path.to_owned(),
                    size: Some(content.len() as u64),
                    mtime_ms: None,
                    content_hash: Some(hash.clone()),
                    source_hash: Some(hash.clone()),
                    target_hash: Some(hash),
                    last_synced_at: Some("2026-08-22T00:00:00Z".to_owned()),
                },
            )]),
        }
    }

    #[test]
    fn advanced_mode_is_explicit_and_default_remains_one_way() {
        assert_eq!(
            AdvancedSyncSettings::default().mode,
            AdvancedSyncMode::PrivateToGit
        );
        let disabled = AdvancedSyncSettings {
            mode: AdvancedSyncMode::Bidirectional,
            ..AdvancedSyncSettings::default()
        };
        assert_eq!(
            disabled.validate().unwrap_err().code,
            ErrorCode::SecurityBlocked
        );
    }

    #[test]
    fn one_to_many_keeps_profiles_identities_and_failures_independent() {
        let (_temp, private, git_one) = roots();
        let git_two = private.parent().unwrap().join("git-two");
        fs::create_dir(&git_two).unwrap();
        fs::write(private.join("safe.txt"), b"safe").unwrap();
        let missing = private.parent().unwrap().join("missing");
        let context = |pair: &str, target: &Path, identity: &str, profile: &str| SyncPlanContext {
            pair_id: pair.to_owned(),
            source_root: private.to_string_lossy().into(),
            target_root: target.to_string_lossy().into(),
            profile_id: profile.to_owned(),
            git_identity_id: Some(identity.to_owned()),
            profile_version: 1,
            identity_version: "v1".to_owned(),
            include_rules: Vec::new(),
            exclude_rules: Vec::new(),
            sensitive_rules: Vec::new(),
            required_rules: Vec::new(),
            preserved_rules: Vec::new(),
            forbidden_rules: Vec::new(),
        };
        let result = plan_one_to_many(
            &MemoryManifests::default(),
            &[
                context("one", &git_one, "account-one", "profile-one"),
                context("two", &git_two, "account-two", "profile-two"),
                context("broken", &missing, "account-three", "profile-three"),
            ],
        );
        assert_eq!(result.ready, 2);
        assert_eq!(result.blocked, 1);
        assert_eq!(
            result.targets[0].git_identity_id.as_deref(),
            Some("account-one")
        );
        assert_eq!(
            result.targets[1].git_identity_id.as_deref(),
            Some("account-two")
        );
        assert!(result.targets[2].error.is_some());
    }

    #[test]
    fn three_way_detects_both_changed_git_only_delete_and_newline_conflicts() {
        let (_temp, private, git) = roots();
        fs::write(private.join("both.txt"), b"private\n").unwrap();
        fs::write(git.join("both.txt"), b"git\r\n").unwrap();
        fs::write(private.join("git-delete.txt"), b"base").unwrap();
        let mut base = baseline("both.txt", b"base\n");
        base.entries
            .extend(baseline("git-delete.txt", b"base").entries);
        let plan = plan_bidirectional("pair", &private, &git, Some(&base), &advanced()).unwrap();
        let both = plan
            .items
            .iter()
            .find(|item| item.relative_path == "both.txt")
            .unwrap();
        assert_eq!(both.change, BidirectionalChange::BothChanged);
        assert!(both.requires_resolution);
        let deleted = plan
            .items
            .iter()
            .find(|item| item.relative_path == "git-delete.txt")
            .unwrap();
        assert_eq!(deleted.change, BidirectionalChange::GitDeleted);
        assert!(deleted.delete_risk && deleted.requires_resolution);
    }

    #[test]
    fn case_only_paths_are_explicit_conflicts() {
        let (_temp, private, git) = roots();
        fs::write(private.join("Readme.md"), b"private").unwrap();
        fs::write(git.join("README.md"), b"git").unwrap();
        let plan = plan_bidirectional("pair", &private, &git, None, &advanced()).unwrap();
        assert_eq!(
            plan.items
                .iter()
                .filter(|item| item.change == BidirectionalChange::CaseCollision)
                .count(),
            2
        );
        assert!(plan.items.iter().all(|item| item.requires_resolution));
    }

    #[test]
    fn exact_hash_rename_is_only_a_suggestion() {
        let (_temp, private, git) = roots();
        fs::write(private.join("new-name.txt"), b"same body").unwrap();
        fs::write(git.join("old-name.txt"), b"same body").unwrap();
        let base = baseline("old-name.txt", b"same body");
        let plan = plan_bidirectional("pair", &private, &git, Some(&base), &advanced()).unwrap();
        assert!(plan.renames.iter().any(|rename| {
            rename.side == RenameSide::Private
                && rename.from_path == "old-name.txt"
                && rename.to_path == "new-name.txt"
        }));
        assert!(plan.warnings[0].message.contains("misidentified"));
    }

    #[test]
    fn git_metadata_and_credentials_are_blocked_from_private_inbound() {
        let (_temp, private, git) = roots();
        fs::create_dir(git.join(".git")).unwrap();
        fs::write(git.join(".git/config"), b"remote test fixture").unwrap();
        fs::write(git.join(".env"), b"TOKEN=test-only").unwrap();
        let plan = plan_bidirectional("pair", &private, &git, None, &advanced()).unwrap();
        assert_eq!(plan.inbound_blocked, 1);
        assert!(plan
            .items
            .iter()
            .all(|item| !item.relative_path.starts_with(".git/")));
        assert!(plan.items.iter().all(|item| {
            !matches!(item.relative_path.as_str(), ".git/config" | ".env")
                || item.change == BidirectionalChange::BlockedInbound
        }));
    }

    #[test]
    fn production_policy_blocks_both_directions_and_binds_profile_version() {
        let (_temp, private, git) = roots();
        fs::write(private.join("excluded.txt"), b"private").unwrap();
        fs::write(git.join("forbidden.txt"), b"git").unwrap();
        fs::write(
            private.join("secret.txt"),
            b"-----BEGIN PRIVATE KEY-----\nfixture\n-----END PRIVATE KEY-----",
        )
        .unwrap();
        let mut profile = crate::repositories::SyncProfile::mvp("profile", "safe", "now");
        profile.exclude_rules = vec!["excluded.txt".into()];
        profile.forbidden_rules = vec!["forbidden.txt".into()];
        let plan =
            plan_bidirectional_with_policy("pair", &private, &git, None, &advanced(), &profile)
                .unwrap();
        assert_eq!(plan.inbound_blocked, 3);
        let decisions = plan
            .items
            .iter()
            .map(|item| ConflictDecision {
                relative_path: item.relative_path.clone(),
                resolution: AdvancedConflictResolution::UsePrivate,
                manual_content: None,
            })
            .collect::<Vec<_>>();
        assert!(resolve_conflicts(&plan, &decisions).is_err());
        profile.version += 1;
        let changed =
            plan_bidirectional_with_policy("pair", &private, &git, None, &advanced(), &profile)
                .unwrap();
        assert_ne!(plan.plan_token, changed.plan_token);
    }

    #[test]
    fn production_policy_rejects_invalid_rules_and_missing_required_entries() {
        let (_temp, private, git) = roots();
        let mut profile = crate::repositories::SyncProfile::mvp("profile", "safe", "now");
        profile.required_rules = vec!["README.md".into()];
        assert!(plan_bidirectional_with_policy(
            "pair",
            &private,
            &git,
            None,
            &advanced(),
            &profile
        )
        .is_err());
        profile.required_rules.clear();
        profile.exclude_rules = vec!["[".into()];
        assert!(plan_bidirectional_with_policy(
            "pair",
            &private,
            &git,
            None,
            &advanced(),
            &profile
        )
        .is_err());
    }

    #[test]
    fn private_secret_blocks_entire_apply_before_any_write() {
        let (_temp, private, git) = roots();
        fs::write(private.join(".env"), b"fixture-secret").unwrap();
        fs::write(private.join("public.txt"), b"public").unwrap();
        let settings = advanced();
        let plan = plan_bidirectional("pair", &private, &git, None, &settings).unwrap();
        let resolution = resolve_conflicts(&plan, &[]).unwrap();
        let request = AdvancedApplyRequest {
            plan,
            settings,
            resolution,
            decisions: vec![],
            confirmation_token: "fixture".into(),
        };
        let error = apply_bidirectional(&private, &git, &request).unwrap_err();
        assert_eq!(error.code, ErrorCode::SecurityBlocked);
        assert_eq!(fs::read_dir(&git).unwrap().count(), 0);
    }

    #[test]
    fn manual_merge_rehashes_and_binary_requires_side_selection() {
        let (_temp, private, git) = roots();
        fs::write(private.join("conflict.txt"), b"private").unwrap();
        fs::write(git.join("conflict.txt"), b"git").unwrap();
        let plan = plan_bidirectional(
            "pair",
            &private,
            &git,
            Some(&baseline("conflict.txt", b"base")),
            &advanced(),
        )
        .unwrap();
        let resolve = |content: &[u8]| {
            resolve_conflicts(
                &plan,
                &[ConflictDecision {
                    relative_path: "conflict.txt".to_owned(),
                    resolution: AdvancedConflictResolution::ManualMerge,
                    manual_content: Some(content.to_vec()),
                }],
            )
            .unwrap()
        };
        assert_ne!(
            resolve(b"merged one").resolution_token,
            resolve(b"merged two").resolution_token
        );

        fs::write(private.join("binary.bin"), b"private\0binary").unwrap();
        fs::write(git.join("binary.bin"), b"git\0binary").unwrap();
        let mut base = baseline("binary.bin", b"base\0binary");
        base.entries
            .extend(baseline("conflict.txt", b"base").entries);
        let binary_plan =
            plan_bidirectional("pair", &private, &git, Some(&base), &advanced()).unwrap();
        let error = resolve_conflicts(
            &binary_plan,
            &[
                ConflictDecision {
                    relative_path: "binary.bin".to_owned(),
                    resolution: AdvancedConflictResolution::ManualMerge,
                    manual_content: Some(b"merged".to_vec()),
                },
                ConflictDecision {
                    relative_path: "conflict.txt".to_owned(),
                    resolution: AdvancedConflictResolution::Skip,
                    manual_content: None,
                },
            ],
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
    }

    #[test]
    fn batch_execution_continues_after_partial_failure() {
        struct Executor;
        impl PairBatchExecutor for Executor {
            type Output = String;
            fn execute_pair(&self, pair_id: &str) -> Result<Self::Output, ApiError> {
                if pair_id == "broken" {
                    Err(api_error(ErrorCode::IoError, "fixture failure"))
                } else {
                    Ok(format!("audit:{pair_id}"))
                }
            }
        }
        let results = execute_one_to_many(
            &["one".to_owned(), "broken".to_owned(), "two".to_owned()],
            &Executor,
        );
        assert!(results[0].output.is_some());
        assert!(results[1].error.is_some());
        assert!(results[2].output.is_some());
    }
}
