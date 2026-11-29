use blake3::Hasher;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::domain::sync::{DiffOptions, PlanBinding, SyncManifest, SyncPlan};
use crate::services::diff::{plan_directory_diff, DiffError};

pub const DEFAULT_PLAN_TTL: Duration = Duration::from_secs(15 * 60);

/// Resolved Pair/Profile context. The pairing service owns ID/path validation;
/// this service binds those immutable versions to a read-only plan token.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPlanContext {
    pub pair_id: String,
    pub source_root: String,
    pub target_root: String,
    pub profile_id: String,
    pub git_identity_id: Option<String>,
    pub profile_version: u64,
    pub identity_version: String,
    pub include_rules: Vec<String>,
    pub exclude_rules: Vec<String>,
    pub sensitive_rules: Vec<String>,
    pub required_rules: Vec<String>,
    pub preserved_rules: Vec<String>,
    pub forbidden_rules: Vec<String>,
}

pub fn create_bound_sync_plan(
    context: &SyncPlanContext,
    baseline: Option<SyncManifest>,
    include_unchanged: bool,
) -> Result<SyncPlan, DiffError> {
    let options = DiffOptions {
        baseline,
        include_unchanged,
        include_rules: context.include_rules.clone(),
        exclude_rules: context.exclude_rules.clone(),
        sensitive_rules: context.sensitive_rules.clone(),
        required_rules: context.required_rules.clone(),
        preserved_rules: context.preserved_rules.clone(),
        forbidden_rules: context.forbidden_rules.clone(),
        ..DiffOptions::default()
    };
    let mut plan = plan_directory_diff(
        Path::new(&context.source_root),
        Path::new(&context.target_root),
        &options,
    )?;
    let now = SystemTime::now();
    let source_version_hash = tree_version_hash(&plan.manifest, true);
    let target_version_hash = tree_version_hash(&plan.manifest, false);
    let profile_version_hash = profile_context_hash(context);
    let identity_version_hash = hash_parts(&[
        context.git_identity_id.as_deref().unwrap_or("none"),
        &context.identity_version,
    ]);
    let created_at = timestamp(now);
    let expires_at = timestamp(now + DEFAULT_PLAN_TTL);
    let plan_token = hash_parts(&[
        &context.pair_id,
        &source_version_hash,
        &target_version_hash,
        &profile_version_hash,
        &identity_version_hash,
        &expires_at,
    ]);
    plan.binding = Some(PlanBinding {
        pair_id: context.pair_id.clone(),
        source_root: context.source_root.clone(),
        target_root: context.target_root.clone(),
        profile_id: context.profile_id.clone(),
        git_identity_id: context.git_identity_id.clone(),
        source_version_hash,
        target_version_hash,
        profile_version_hash,
        identity_version_hash,
        created_at,
        expires_at,
        plan_token,
    });
    Ok(plan)
}

/// Verifies the immutable Pair/Profile/Identity context. Filesystem versions
/// are verified separately by rebuilding the plan immediately before apply.
pub fn plan_binding_is_current(binding: &PlanBinding, current: &SyncPlanContext) -> bool {
    binding.pair_id == current.pair_id
        && binding.source_root == current.source_root
        && binding.target_root == current.target_root
        && binding.profile_id == current.profile_id
        && binding.git_identity_id == current.git_identity_id
        && binding.profile_version_hash == profile_context_hash(current)
        && binding.identity_version_hash
            == hash_parts(&[
                current.git_identity_id.as_deref().unwrap_or("none"),
                &current.identity_version,
            ])
}

/// Plan tokens are self-contained integrity bindings, not authorization
/// credentials. A separate single-use confirmation token is still required.
pub fn plan_token_is_valid(binding: &PlanBinding) -> bool {
    binding.plan_token
        == hash_parts(&[
            &binding.pair_id,
            &binding.source_version_hash,
            &binding.target_version_hash,
            &binding.profile_version_hash,
            &binding.identity_version_hash,
            &binding.expires_at,
        ])
}

pub fn plan_is_expired(binding: &PlanBinding, now: SystemTime) -> bool {
    parse_timestamp(&binding.expires_at).is_none_or(|expires| now > expires)
}

fn parse_timestamp(value: &str) -> Option<SystemTime> {
    let millis = value.strip_prefix("unix-ms:")?.parse::<u64>().ok()?;
    Some(UNIX_EPOCH + Duration::from_millis(millis))
}

fn tree_version_hash(manifest: &SyncManifest, source: bool) -> String {
    let mut hasher = Hasher::new();
    for (path, entry) in &manifest.entries {
        hasher.update(path.as_bytes());
        hasher.update(&[0]);
        if let Some(hash) = if source {
            &entry.source_hash
        } else {
            &entry.target_hash
        } {
            hasher.update(hash.as_bytes());
        } else {
            hasher.update(entry.size.unwrap_or_default().to_string().as_bytes());
            hasher.update(entry.mtime_ms.unwrap_or_default().to_string().as_bytes());
        }
        hasher.update(&[0xff]);
    }
    hasher.finalize().to_hex().to_string()
}

fn profile_context_hash(context: &SyncPlanContext) -> String {
    let policy = serde_json::to_string(&(
        &context.include_rules,
        &context.exclude_rules,
        &context.sensitive_rules,
        &context.required_rules,
        &context.preserved_rules,
        &context.forbidden_rules,
    ))
    .unwrap_or_default();
    hash_parts(&[
        &context.profile_id,
        &context.profile_version.to_string(),
        &policy,
    ])
}

fn hash_parts(parts: &[&str]) -> String {
    let mut hasher = Hasher::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update(&[0]);
    }
    hasher.finalize().to_hex().to_string()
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
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn profile_change_makes_binding_stale() {
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("target");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(source.join("safe.txt"), "safe").unwrap();
        let mut context = SyncPlanContext {
            pair_id: "pair-1".into(),
            source_root: source.to_string_lossy().into(),
            target_root: target.to_string_lossy().into(),
            profile_id: "profile-1".into(),
            git_identity_id: Some("identity-1".into()),
            profile_version: 1,
            identity_version: "2026-08-22T00:00:00Z".into(),
            include_rules: Vec::new(),
            exclude_rules: Vec::new(),
            sensitive_rules: Vec::new(),
            required_rules: Vec::new(),
            preserved_rules: Vec::new(),
            forbidden_rules: Vec::new(),
        };
        let plan = create_bound_sync_plan(&context, None, false).unwrap();
        assert!(plan_binding_is_current(
            plan.binding.as_ref().unwrap(),
            &context
        ));
        context.profile_version = 2;
        assert!(!plan_binding_is_current(
            plan.binding.as_ref().unwrap(),
            &context
        ));
        context.profile_version = 1;
        context.exclude_rules.push("dist/**".into());
        assert!(!plan_binding_is_current(
            plan.binding.as_ref().unwrap(),
            &context
        ));
    }
}
