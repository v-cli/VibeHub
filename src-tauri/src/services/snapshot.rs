//! Snapshot application service. `vv` remains the system of record; this service never stores
//! snapshot bodies or private store paths in SQLite.

use crate::adapters::command::PrepareContext;
use crate::adapters::vv::VvAdapter;
use crate::domain::snapshot::{
    CreateSnapshotRequest, SnapshotDetail, SnapshotProjectStatus, SnapshotStoreKind,
    SnapshotStoreState, SnapshotStoreStatus, SnapshotSummary,
};
use crate::error::{ApiError, ErrorCode};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use uuid::Uuid;

pub type SnapshotFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, ApiError>> + Send + 'a>>;

/// Execution boundary normally backed by `VvAdapter` + `CommandOrchestrator`.
pub trait SnapshotCommandExecutor: Send + Sync {
    fn execute<'a>(
        &'a self,
        operation: &'a str,
        project: &'a Path,
        arguments: BTreeMap<String, Value>,
        dry_run: bool,
    ) -> SnapshotFuture<'a>;
}

/// Production executor composition. Command registration/IPC ownership remains with TODO 27.
pub struct VvSnapshotExecutor {
    adapter: Arc<VvAdapter>,
    orchestrator: Arc<crate::services::command_orchestrator::CommandOrchestrator>,
    executable: PathBuf,
}

impl VvSnapshotExecutor {
    pub fn new(
        adapter: Arc<VvAdapter>,
        orchestrator: Arc<crate::services::command_orchestrator::CommandOrchestrator>,
        executable: PathBuf,
    ) -> Self {
        Self {
            adapter,
            orchestrator,
            executable,
        }
    }
}

impl SnapshotCommandExecutor for VvSnapshotExecutor {
    fn execute<'a>(
        &'a self,
        operation: &'a str,
        project: &'a Path,
        arguments: BTreeMap<String, Value>,
        dry_run: bool,
    ) -> SnapshotFuture<'a> {
        Box::pin(async move {
            let spec = self.adapter.spec(operation)?;
            let prepared = self.adapter.prepare(
                operation,
                PrepareContext {
                    executable: &self.executable,
                    request_id: Uuid::new_v4(),
                    arguments: &arguments,
                    cwd: Some(project),
                    dry_run,
                    has_identity: false,
                    trusted_executable: true,
                },
            )?;
            let result = self
                .orchestrator
                .execute(spec, prepared, Some("snapshot-project".to_owned()))
                .await?;
            result.data.ok_or_else(|| {
                api_error(
                    ErrorCode::MalformedOutput,
                    "VibeVersion result did not contain snapshot data.",
                    false,
                )
            })
        })
    }
}

pub struct SnapshotService<E> {
    executor: E,
}

impl<E: SnapshotCommandExecutor> SnapshotService<E> {
    pub fn new(executor: E) -> Self {
        Self { executor }
    }

    pub async fn status(&self, project: &Path) -> Result<SnapshotProjectStatus, ApiError> {
        let value = self
            .executor
            .execute(
                "show",
                project,
                args([("project", path_value(project)?)]),
                false,
            )
            .await
            .map_err(stabilize_snapshot_error)?;
        decode(value, "VibeVersion returned an invalid project status.")
    }

    pub async fn initialize(
        &self,
        project: &Path,
        external_store: Option<&Path>,
    ) -> Result<SnapshotProjectStatus, ApiError> {
        let mut arguments = BTreeMap::new();
        arguments.insert("project".to_owned(), path_value(project)?);
        if let Some(store) = external_store {
            arguments.insert("store".to_owned(), path_value(store)?);
        }
        let value = self
            .executor
            .execute("init", project, arguments, false)
            .await
            .map_err(stabilize_snapshot_error)?;
        decode(
            value,
            "VibeVersion returned an invalid initialization result.",
        )
    }

    pub async fn save(
        &self,
        project: &Path,
        request: CreateSnapshotRequest,
    ) -> Result<SnapshotDetail, ApiError> {
        validate_metadata(
            request.label.as_deref(),
            request.description.as_deref(),
            &request.tags,
        )?;
        let mut arguments = args([("project", path_value(project)?)]);
        insert_optional(&mut arguments, "label", request.label);
        insert_optional(&mut arguments, "description", request.description);
        if !request.tags.is_empty() {
            arguments.insert(
                "tags".to_owned(),
                Value::Array(request.tags.into_iter().map(Value::String).collect()),
            );
        }
        let value = self
            .executor
            .execute("save", project, arguments, false)
            .await
            .map_err(stabilize_snapshot_error)?;
        decode(value, "VibeVersion returned invalid snapshot metadata.")
    }

    pub async fn list(&self, project: &Path) -> Result<Vec<SnapshotSummary>, ApiError> {
        let value = self
            .executor
            .execute(
                "list",
                project,
                args([("project", path_value(project)?)]),
                false,
            )
            .await
            .map_err(stabilize_snapshot_error)?;
        decode(value, "VibeVersion returned an invalid snapshot list.")
    }

    pub async fn show(
        &self,
        project: &Path,
        snapshot_id: &str,
    ) -> Result<SnapshotDetail, ApiError> {
        validate_snapshot_id(snapshot_id)?;
        let value = self
            .executor
            .execute(
                "show",
                project,
                args([
                    ("project", path_value(project)?),
                    ("snapshot", Value::String(snapshot_id.to_owned())),
                ]),
                false,
            )
            .await
            .map_err(stabilize_snapshot_error)?;
        decode(value, "VibeVersion returned invalid snapshot details.")
    }

    /// TODO 11 exposes restore only as an impact preview. Applying it is deliberately blocked.
    pub async fn preview_restore(
        &self,
        project: &Path,
        snapshot_id: &str,
    ) -> Result<Value, ApiError> {
        validate_snapshot_id(snapshot_id)?;
        self.executor
            .execute(
                "restore",
                project,
                args([
                    ("project", path_value(project)?),
                    ("snapshot", Value::String(snapshot_id.to_owned())),
                    ("impactPreview", Value::Bool(true)),
                ]),
                true,
            )
            .await
            .map_err(stabilize_snapshot_error)
    }

    pub fn apply_restore(&self) -> Result<(), ApiError> {
        Err(api_error(
            ErrorCode::SecurityBlocked,
            "Snapshot restore requires the separate confirmed restore workflow.",
            false,
        ))
    }
}

fn decode<T: DeserializeOwned>(value: Value, message: &str) -> Result<T, ApiError> {
    serde_json::from_value(value).map_err(|_| api_error(ErrorCode::MalformedOutput, message, false))
}

fn args<const N: usize>(items: [(&str, Value); N]) -> BTreeMap<String, Value> {
    items
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn insert_optional(arguments: &mut BTreeMap<String, Value>, key: &str, value: Option<String>) {
    if let Some(value) = value {
        arguments.insert(key.to_owned(), Value::String(value));
    }
}

fn path_value(path: &Path) -> Result<Value, ApiError> {
    if !path.is_absolute() || path.as_os_str().is_empty() {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "Snapshot paths must be absolute.",
            false,
        ));
    }
    Ok(Value::String(path.to_string_lossy().into_owned()))
}

fn validate_metadata(
    label: Option<&str>,
    description: Option<&str>,
    tags: &[String],
) -> Result<(), ApiError> {
    if label.is_some_and(|value| value.len() > 200)
        || description.is_some_and(|value| value.len() > 4_000)
        || tags.len() > 64
        || tags.iter().any(|tag| tag.is_empty() || tag.len() > 100)
    {
        return Err(api_error(
            ErrorCode::InvalidArgument,
            "Snapshot metadata exceeds the supported limits.",
            false,
        ));
    }
    Ok(())
}

fn validate_snapshot_id(id: &str) -> Result<(), ApiError> {
    if id.is_empty()
        || id.len() > 200
        || !id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
    {
        return Err(api_error(
            ErrorCode::InvalidArgument,
            "Snapshot identifier is invalid.",
            false,
        ));
    }
    Ok(())
}

/// Converts tool-specific offline failures into a stable, path-free API error.
fn stabilize_snapshot_error(error: ApiError) -> ApiError {
    let tool_code = error
        .details
        .as_ref()
        .and_then(|details| details.get("toolCode"))
        .and_then(Value::as_str);
    if tool_code == Some("SNAPSHOT_STORE_OFFLINE")
        || (error.code == ErrorCode::DependencyMissing
            && error.message.to_ascii_lowercase().contains("store"))
    {
        return ApiError {
            code: ErrorCode::DependencyMissing,
            message: "Snapshot storage is offline or unavailable.".to_owned(),
            retryable: true,
            details: Some(BTreeMap::from([(
                "recoverySuggestion".to_owned(),
                json!("Reconnect the configured snapshot storage, then retry the operation."),
            )])),
        };
    }
    // Do not propagate tool messages/details because they may contain private snapshot paths.
    ApiError {
        code: error.code,
        message: match error.code {
            ErrorCode::ProcessCancelled => "Snapshot operation was cancelled.",
            ErrorCode::OutputLimitExceeded => "Snapshot output exceeded the safe limit.",
            ErrorCode::ProtocolMismatch => "VibeVersion protocol is incompatible.",
            _ => "Snapshot operation failed.",
        }
        .to_owned(),
        retryable: error.retryable,
        details: None,
    }
}

pub fn offline_status(kind: SnapshotStoreKind) -> SnapshotStoreStatus {
    SnapshotStoreStatus {
        kind,
        state: SnapshotStoreState::Offline,
        label: "Configured snapshot storage".to_owned(),
        recovery_suggestion: Some(
            "Reconnect the configured snapshot storage, then retry the operation.".to_owned(),
        ),
    }
}

fn api_error(code: ErrorCode, message: impl Into<String>, retryable: bool) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable,
        details: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct FakeExecutor {
        result: Result<Value, ApiError>,
        calls: Arc<Mutex<Vec<(String, bool)>>>,
    }

    impl SnapshotCommandExecutor for FakeExecutor {
        fn execute<'a>(
            &'a self,
            operation: &'a str,
            _project: &'a Path,
            _arguments: BTreeMap<String, Value>,
            dry_run: bool,
        ) -> SnapshotFuture<'a> {
            self.calls
                .lock()
                .unwrap()
                .push((operation.to_owned(), dry_run));
            let result = self.result.clone();
            Box::pin(async move { result })
        }
    }

    type FakeService = (
        SnapshotService<FakeExecutor>,
        Arc<Mutex<Vec<(String, bool)>>>,
    );

    fn service(result: Result<Value, ApiError>) -> FakeService {
        let calls = Arc::new(Mutex::new(Vec::new()));
        (
            SnapshotService::new(FakeExecutor {
                result,
                calls: calls.clone(),
            }),
            calls,
        )
    }

    #[tokio::test]
    async fn lists_metadata_without_snapshot_body_contract() {
        let (service, _) = service(Ok(json!([{
            "id": "snap-1", "createdAt": "2026-08-22T10:00:00Z", "label": "safe",
            "description": null, "fileCount": 2, "totalBytes": 10
        }])));
        let project = tempfile::tempdir().unwrap();
        let snapshots = service.list(project.path()).await.unwrap();
        assert_eq!(snapshots[0].id, "snap-1");
        assert!(!serde_json::to_string(&snapshots).unwrap().contains("body"));
    }

    #[tokio::test]
    async fn restore_is_preview_only() {
        let (service, calls) = service(Ok(json!({"affected": 1})));
        let project = tempfile::tempdir().unwrap();
        service
            .preview_restore(project.path(), "snap-1")
            .await
            .unwrap();
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            &[("restore".to_owned(), true)]
        );
        assert_eq!(
            service.apply_restore().unwrap_err().code,
            ErrorCode::SecurityBlocked
        );
    }

    #[tokio::test]
    async fn store_offline_error_drops_private_path_and_adds_recovery() {
        let private = "/Volumes/Private Alice/snapshots";
        let (service, _) = service(Err(ApiError {
            code: ErrorCode::DependencyMissing,
            message: format!("store offline: {private}"),
            retryable: true,
            details: Some(BTreeMap::from([(
                "toolCode".to_owned(),
                Value::String("SNAPSHOT_STORE_OFFLINE".to_owned()),
            )])),
        }));
        let project = tempfile::tempdir().unwrap();
        let error = service.list(project.path()).await.unwrap_err();
        assert!(!format!("{error:?}").contains(private));
        assert!(error.details.unwrap().contains_key("recoverySuggestion"));
    }
}
