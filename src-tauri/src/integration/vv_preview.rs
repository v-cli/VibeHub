use super::{api_error, failure, success, workspace_path_key, AppState};
use crate::{
    adapters::protocol::{parse_capabilities, parse_result, ProtocolResult},
    domain::ApiResult,
    error::{ApiError, ErrorCode},
    repositories::ProjectRepository,
    services::process_runner::{ProcessRequest, ProcessRunner},
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    path::{Component, Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

mod reviewed;
pub(crate) use reviewed::SaveConfirmations;
pub use reviewed::{SaveOutcome, SaveReview};

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VvSavePreview {
    project: PathBuf,
    archive_directory: PathBuf,
    tag: String,
    index_state: IndexState,
    file_count: u64,
    total_uncompressed_bytes: u64,
    files: Vec<PreviewFile>,
    omitted_files: u64,
    version_update: VersionUpdate,
    archive_created: bool,
    hooks_run: bool,
    cloud_copied: bool,
    apply_supported: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum IndexState {
    Checked,
    Missing,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewFile {
    path: String,
    bytes: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VersionUpdate {
    path: String,
    kind: VersionKind,
    included_in_zip: bool,
    after: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum VersionKind {
    Create,
    Replace,
}

impl AppState {
    pub async fn preview_vv_save(&self, project_id: &str, tag: &str) -> ApiResult<VvSavePreview> {
        match self.vv_preview(project_id, tag).await {
            Ok(preview) => success(preview),
            Err(error) => failure(error),
        }
    }

    async fn vv_preview(&self, project_id: &str, tag: &str) -> Result<VvSavePreview, ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "VV save previews through Hub are available on Linux only.",
                false,
            ));
        }
        if tag.trim().is_empty() || tag.len() > 200 || tag.chars().any(char::is_control) {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "Enter one version tag, up to 200 UTF-8 bytes.",
                false,
            ));
        }
        let (root, binary) = self.vv_target(project_id)?;
        let (probe, output) = self
            .run_vv_preview_cli(&binary, vec!["capabilities".into()])
            .await?;
        if !probe.ok {
            return Err(invalid_report());
        }
        let capabilities = parse_capabilities(&output)?;
        let mut ops = capabilities
            .commands
            .iter()
            .filter(|cmd| cmd.name == "save-preview");
        if !ops.next().is_some_and(|cmd| {
            cmd.read_only
                && cmd.extensions.get("requiresNetwork") == Some(&serde_json::Value::Bool(false))
        }) || ops.next().is_some()
        {
            return Err(api_error(
                ErrorCode::ProtocolMismatch,
                "Installed VV does not support the offline save preview. No save was attempted.",
                false,
            ));
        }
        let (result, _) = self
            .run_vv_preview_cli(
                &binary,
                vec![
                    "save-preview".into(),
                    "--project".into(),
                    root.as_os_str().into(),
                    format!("--tag={tag}").into(),
                ],
            )
            .await?;
        if result.tool_version != capabilities.tool_version {
            return Err(invalid_report());
        }
        if !result.ok {
            return Err(vv_preview_error(&result));
        }
        parse_preview(result.data.ok_or_else(invalid_report)?, &root, tag)
    }

    fn vv_target(&self, project_id: &str) -> Result<(PathBuf, PathBuf), ApiError> {
        let project = self
            .repository
            .get_project(project_id)
            .map_err(|e| e.to_api_error())?
            .filter(|p| !p.hidden && !p.missing)
            .ok_or_else(|| {
                api_error(
                    ErrorCode::NotFound,
                    "Choose an available Hub project.",
                    false,
                )
            })?;
        let root = std::fs::canonicalize(&project.path)
            .ok()
            .filter(|path| path.is_dir() && workspace_path_key(path) == project.path_key)
            .ok_or_else(|| {
                api_error(
                    ErrorCode::PathInvalid,
                    "The project path changed; review the workspace first.",
                    false,
                )
            })?;
        let hint = "Refresh an approved VibeVersion installation in CLI Tools.";
        let binary = self.healthy_tool_executable("vv", hint)?;
        if std::fs::canonicalize(&binary).ok().as_deref() != Some(binary.as_path()) {
            return Err(api_error(ErrorCode::DependencyMissing, hint, false));
        }
        Ok((root, binary))
    }

    async fn run_vv_preview_cli(
        &self,
        binary: &Path,
        mut args: Vec<OsString>,
    ) -> Result<(ProtocolResult, Vec<u8>), ApiError> {
        let reviewed = args
            .first()
            .is_some_and(|arg| arg == "save-review" || arg == "save-apply");
        let id = Uuid::new_v4();
        args.extend([
            "--json".into(),
            "--non-interactive".into(),
            "--request-id".into(),
            id.to_string().into(),
        ]);
        let mut request = ProcessRequest::new(binary.to_owned(), id);
        request.args = args;
        request.timeout = Duration::from_secs(if reviewed { 300 } else { 25 });
        request.stdout_limit = if reviewed { 768 * 1024 } else { 256 * 1024 };
        request.stderr_limit = 16 * 1024;
        for key in ["HOME", "XDG_CONFIG_HOME", "VV_ARCHIVE_ROOT"] {
            if let Some(value) = std::env::var_os(key) {
                request.env_allowlist.insert(key.into(), value);
            }
        }
        let output = self
            .process_runner
            .run(request, None)
            .await
            .map_err(|err| {
                api_error(
                    err.code,
                    "VV did not return a bounded preview response.",
                    false,
                )
            })?;
        let result = parse_result(&output.stdout)?;
        if result.tool != "vv"
            || result.request_id != id.to_string()
            || output.exit_code.is_none()
            || result.ok != (output.exit_code == Some(0))
        {
            return Err(invalid_report());
        }
        Ok((result, output.stdout))
    }
}

fn vv_preview_error(result: &ProtocolResult) -> ApiError {
    let (code, message) = match result.error.as_ref().map(|err| err.code.as_str()) {
        Some("NOT_INITIALIZED") => (ErrorCode::NotFound, "No VV identity found. Initialize this project explicitly in the CLI if intended."),
        Some("INDEX_INVALID" | "STORE_REVIEW_REQUIRED") => (ErrorCode::Conflict, "The archive store requires review. Check archive diagnostics; nothing was rebuilt."),
        Some("TAG_ALREADY_INDEXED") => (ErrorCode::Conflict, "That version tag is already in the archive index. Choose another tag."),
        Some("REVIEW_LIMIT") => (ErrorCode::OutputLimitExceeded, "VV could not review the full scope within its pilot limits."),
        _ => (ErrorCode::Conflict, "VV could not inspect the save scope. Check project and archive configuration before retrying."),
    };
    api_error(code, message, false)
}

fn parse_preview(
    value: serde_json::Value,
    root: &Path,
    tag: &str,
) -> Result<VvSavePreview, ApiError> {
    let preview: VvSavePreview = serde_json::from_value(value).map_err(|_| invalid_report())?;
    if preview.project != root
        || preview.tag != tag
        || !preview.archive_directory.is_absolute()
        || preview.archive_directory.starts_with(root)
        || root.starts_with(&preview.archive_directory)
        || preview
            .archive_directory
            .components()
            .any(|part| matches!(part, Component::CurDir | Component::ParentDir))
        || preview.archive_created
        || preview.hooks_run
        || preview.cloud_copied
        || preview.apply_supported
        || preview.version_update.path != "VERSION"
        || preview.version_update.after != "archive_and_index"
        || preview.file_count == 0
        || preview.files.len() > 64
        || (preview.files.len() as u64).checked_add(preview.omitted_files)
            != Some(preview.file_count)
        || preview
            .files
            .iter()
            .any(|f| !safe_relative(&f.path) || f.bytes > preview.total_uncompressed_bytes)
    {
        return Err(invalid_report());
    }
    Ok(preview)
}

fn safe_relative(path: &str) -> bool {
    !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn invalid_report() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VV returned an invalid or out-of-scope save preview.",
        false,
    )
}
