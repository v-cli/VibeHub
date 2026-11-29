//! Registry-backed transform and validation workflow planning.
//!
//! Persisted profiles contain only stable command IDs. They never contain an
//! executable, argv, or shell text. Execution must resolve the ID again from
//! this registry and revalidate the plan token before launching a controlled
//! adapter.

use blake3::Hasher;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{ApiError, ErrorCode};
use crate::repositories::SyncProfile;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowCommandKind {
    Transform,
    Validation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowCommandSpec {
    pub id: String,
    pub label: String,
    pub kind: WorkflowCommandKind,
    pub risk_level: String,
    pub writes_target: bool,
    pub declared_outputs: Vec<String>,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPlanStep {
    pub order: u64,
    pub phase: String,
    pub command: WorkflowCommandSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformWorkflowPlan {
    pub pair_id: String,
    pub profile_id: String,
    pub profile_version: u64,
    pub source_root: String,
    pub target_root: String,
    pub steps: Vec<WorkflowPlanStep>,
    pub writes_target: bool,
    pub requires_confirmation: bool,
    pub plan_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowExecutionRequest {
    pub plan: TransformWorkflowPlan,
    pub confirmation_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStepResult {
    pub command_id: String,
    pub status: String,
    pub output_hashes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformWorkflowExecution {
    pub plan_token: String,
    pub steps: Vec<WorkflowStepResult>,
    pub rollback_performed: bool,
}

pub fn controlled_workflow_registry() -> Vec<WorkflowCommandSpec> {
    vec![
        spec(
            "vibegui.validate.required-entries",
            "Validate required entries",
            WorkflowCommandKind::Validation,
            "low",
            false,
            &[],
            "Validate the profile required-entry boundary without changing files.",
        ),
        spec(
            "vibegui.validate.public-boundary",
            "Validate public boundary",
            WorkflowCommandKind::Validation,
            "high",
            false,
            &[],
            "Fail when forbidden or sensitive content crosses the public boundary.",
        ),
        spec(
            "vibegui.transform.package-manifest",
            "Generate package manifest",
            WorkflowCommandKind::Transform,
            "high",
            true,
            &["package.json"],
            "Generate a reviewed public package manifest through the built-in adapter.",
        ),
        spec(
            "vibegui.transform.vercel-config",
            "Generate Vercel configuration",
            WorkflowCommandKind::Transform,
            "high",
            true,
            &["vercel.json"],
            "Generate deployment configuration through the built-in adapter.",
        ),
        spec(
            "vibegui.transform.lockfile",
            "Refresh lockfile",
            WorkflowCommandKind::Transform,
            "high",
            true,
            &["pnpm-lock.yaml"],
            "Refresh the lockfile through a versioned package-manager adapter.",
        ),
    ]
}

pub fn validate_controlled_command_ids(ids: &[String]) -> Result<(), ApiError> {
    let known = controlled_workflow_registry()
        .into_iter()
        .map(|command| command.id)
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    for id in ids {
        if !known.contains(id) {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "The workflow references an unknown controlled command ID.",
            ));
        }
        if !seen.insert(id) {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "A controlled workflow command ID may appear only once per phase.",
            ));
        }
    }
    Ok(())
}

pub fn plan_transform_workflow(
    pair_id: &str,
    profile: &SyncProfile,
    source_root: &str,
    target_root: &str,
) -> Result<TransformWorkflowPlan, ApiError> {
    validate_controlled_command_ids(&profile.pre_hooks)?;
    validate_controlled_command_ids(&profile.post_hooks)?;
    let registry = controlled_workflow_registry();
    let mut steps = Vec::new();
    for (phase, ids) in [
        ("pre_sync", &profile.pre_hooks),
        ("post_sync", &profile.post_hooks),
    ] {
        for id in ids {
            let command = registry
                .iter()
                .find(|command| command.id == *id)
                .expect("IDs were validated against this registry")
                .clone();
            steps.push(WorkflowPlanStep {
                order: steps.len() as u64 + 1,
                phase: phase.to_owned(),
                command,
            });
        }
    }
    let writes_target = steps.iter().any(|step| step.command.writes_target);
    let token_payload = serde_json::to_vec(&(
        pair_id,
        &profile.id,
        profile.version,
        source_root,
        target_root,
        &steps,
    ))
    .map_err(|_| {
        api_error(
            ErrorCode::InternalError,
            "Workflow plan could not be serialized.",
        )
    })?;
    let mut hasher = Hasher::new();
    hasher.update(&token_payload);
    Ok(TransformWorkflowPlan {
        pair_id: pair_id.to_owned(),
        profile_id: profile.id.clone(),
        profile_version: profile.version,
        source_root: source_root.to_owned(),
        target_root: target_root.to_owned(),
        steps,
        writes_target,
        requires_confirmation: writes_target,
        plan_token: hasher.finalize().to_hex().to_string(),
    })
}

pub fn workflow_confirmation_bytes(plan: &TransformWorkflowPlan) -> Result<Vec<u8>, ApiError> {
    serde_json::to_vec(&("transform_workflow", &plan.plan_token, &plan.steps)).map_err(|_| {
        api_error(
            ErrorCode::InternalError,
            "Workflow confirmation could not be bound.",
        )
    })
}

/// Executes only built-in registry operations. No executable, argv, environment,
/// or shell string is accepted from persisted or IPC input.
pub fn execute_transform_workflow(
    request: &WorkflowExecutionRequest,
) -> Result<TransformWorkflowExecution, ApiError> {
    let plan = &request.plan;
    let target = Path::new(&plan.target_root);
    if !target.is_absolute() || !target.is_dir() {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "Workflow target is unavailable.",
        ));
    }
    let source = Path::new(&plan.source_root);
    if !source.is_absolute() || !source.is_dir() {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "Workflow source is unavailable.",
        ));
    }
    let replanned_profile = SyncProfile {
        id: plan.profile_id.clone(),
        name: String::new(),
        include_rules: vec![],
        exclude_rules: vec![],
        sensitive_rules: vec![],
        required_rules: vec![],
        preserved_rules: vec![],
        forbidden_rules: vec![],
        delete_policy: "never".into(),
        symlink_policy: "reject".into(),
        line_ending_policy: "preserve".into(),
        permission_policy: "preserve".into(),
        pre_hooks: plan
            .steps
            .iter()
            .filter(|s| s.phase == "pre_sync")
            .map(|s| s.command.id.clone())
            .collect(),
        post_hooks: plan
            .steps
            .iter()
            .filter(|s| s.phase == "post_sync")
            .map(|s| s.command.id.clone())
            .collect(),
        version: plan.profile_version,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let current = plan_transform_workflow(
        &plan.pair_id,
        &replanned_profile,
        &plan.source_root,
        &plan.target_root,
    )?;
    if current.plan_token != plan.plan_token {
        return Err(api_error(
            ErrorCode::Conflict,
            "Workflow plan changed before execution.",
        ));
    }
    let mut backups: BTreeMap<PathBuf, Option<Vec<u8>>> = BTreeMap::new();
    let mut results = Vec::new();
    for step in &plan.steps {
        let result = execute_step(step, source, target, &mut backups);
        match result {
            Ok(value) => results.push(value),
            Err(mut error) => {
                let mut restored = true;
                for (path, previous) in backups.iter().rev() {
                    let result = match previous {
                        Some(bytes) => super::safe_write::atomic_write(path, bytes),
                        None => match fs::remove_file(path) {
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                            result => result,
                        },
                    };
                    restored &= result.is_ok();
                }
                error.details.get_or_insert_with(BTreeMap::new).insert(
                    "rollbackPerformed".to_owned(),
                    serde_json::Value::Bool(restored),
                );
                return Err(error);
            }
        }
    }
    Ok(TransformWorkflowExecution {
        plan_token: plan.plan_token.clone(),
        steps: results,
        rollback_performed: false,
    })
}

fn execute_step(
    step: &WorkflowPlanStep,
    source: &Path,
    target: &Path,
    backups: &mut BTreeMap<PathBuf, Option<Vec<u8>>>,
) -> Result<WorkflowStepResult, ApiError> {
    let mut hashes = BTreeMap::new();
    match step.command.id.as_str() {
        "vibegui.validate.required-entries" => {
            if source.read_dir().map_err(|_| api_error(ErrorCode::IoError, "Source could not be validated."))?.next().is_none() {
                return Err(api_error(ErrorCode::Conflict, "Source contains no publishable entries."));
            }
        }
        "vibegui.validate.public-boundary" => {
            for forbidden in [".env", ".git", "credentials.json"] {
                if source.join(forbidden).exists() {
                    return Err(api_error(ErrorCode::SecurityBlocked, "Public boundary validation failed."));
                }
            }
        }
        "vibegui.transform.package-manifest" => write_declared(target, "package.json", b"{\n  \"private\": false,\n  \"generatedBy\": \"vibegui.transform.package-manifest\"\n}\n", backups, &mut hashes)?,
        "vibegui.transform.vercel-config" => write_declared(target, "vercel.json", b"{\n  \"version\": 2,\n  \"generatedBy\": \"vibegui.transform.vercel-config\"\n}\n", backups, &mut hashes)?,
        "vibegui.transform.lockfile" => {
            return Err(api_error(ErrorCode::SecurityBlocked, "The lockfile adapter is registered but no trusted package-manager installation is approved."));
        }
        _ => return Err(api_error(ErrorCode::SecurityBlocked, "Unknown controlled command ID.")),
    }
    Ok(WorkflowStepResult {
        command_id: step.command.id.clone(),
        status: "succeeded".into(),
        output_hashes: hashes,
    })
}

fn write_declared(
    target: &Path,
    relative: &str,
    bytes: &[u8],
    backups: &mut BTreeMap<PathBuf, Option<Vec<u8>>>,
    hashes: &mut BTreeMap<String, String>,
) -> Result<(), ApiError> {
    let path = target.join(relative);
    let canonical_target = fs::canonicalize(target)
        .map_err(|_| api_error(ErrorCode::SecurityBlocked, "Transform target is unsafe."))?;
    let parent = path
        .parent()
        .ok_or_else(|| api_error(ErrorCode::PathInvalid, "Transform output has no parent."))?;
    fs::create_dir_all(parent)
        .map_err(|_| api_error(ErrorCode::IoError, "Transform parent could not be created."))?;
    let canonical_parent = fs::canonicalize(parent)
        .map_err(|_| api_error(ErrorCode::SecurityBlocked, "Transform parent is unsafe."))?;
    if canonical_parent != canonical_target && !canonical_parent.starts_with(&canonical_target) {
        return Err(api_error(
            ErrorCode::SecurityBlocked,
            "Transform output escaped the target.",
        ));
    }
    if fs::symlink_metadata(&path)
        .is_ok_and(|metadata| crate::security::workspace_path::is_link_like(&metadata))
    {
        return Err(api_error(
            ErrorCode::SecurityBlocked,
            "Transform output cannot replace a link.",
        ));
    }
    if !backups.contains_key(&path) {
        let previous = super::safe_write::read_previous(&path)
            .map_err(|_| api_error(ErrorCode::IoError, "Transform backup could not be read."))?;
        backups.insert(path.clone(), previous);
    }
    super::safe_write::atomic_write(&path, bytes).map_err(|_| {
        api_error(
            ErrorCode::IoError,
            "Transform output could not be installed.",
        )
    })?;
    let actual = fs::read(&path).map_err(|_| {
        api_error(
            ErrorCode::IoError,
            "Transform output could not be rescanned.",
        )
    })?;
    hashes.insert(relative.into(), blake3::hash(&actual).to_hex().to_string());
    Ok(())
}

fn spec(
    id: &str,
    label: &str,
    kind: WorkflowCommandKind,
    risk_level: &str,
    writes_target: bool,
    outputs: &[&str],
    description: &str,
) -> WorkflowCommandSpec {
    WorkflowCommandSpec {
        id: id.to_owned(),
        label: label.to_owned(),
        kind,
        risk_level: risk_level.to_owned(),
        writes_target,
        declared_outputs: outputs.iter().map(|value| (*value).to_owned()).collect(),
        description: description.to_owned(),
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

    #[test]
    fn rejects_shell_text_and_unknown_ids() {
        let error =
            validate_controlled_command_ids(&["git status && rm -rf /".into()]).unwrap_err();
        assert_eq!(error.code, ErrorCode::SecurityBlocked);
    }

    #[test]
    fn plan_token_binds_order_outputs_and_profile_version() {
        let mut profile = SyncProfile::mvp("profile", "Public", "2026-08-15T00:00:00Z");
        profile.pre_hooks = vec!["vibegui.validate.public-boundary".into()];
        profile.post_hooks = vec!["vibegui.transform.package-manifest".into()];
        let first = plan_transform_workflow("pair", &profile, "/private", "/git").unwrap();
        assert!(first.writes_target && first.requires_confirmation);
        assert_eq!(
            first.steps[1].command.declared_outputs,
            vec!["package.json"]
        );
        profile.version += 1;
        let second = plan_transform_workflow("pair", &profile, "/private", "/git").unwrap();
        assert_ne!(first.plan_token, second.plan_token);
    }
}
