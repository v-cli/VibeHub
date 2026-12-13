use super::{failure, success, workspace_path_key, AppState};
use crate::{
    adapters::acf::{self, Explanation, ProjectStatus},
    domain::ApiResult,
    error::{ApiError, ErrorCode},
    repositories::ProjectRepository,
    services::process_runner::{ProcessRequest, ProcessRunner},
};
use serde_json::Value;
use std::{ffi::OsString, path::Path, time::Duration};
use uuid::Uuid;

impl AppState {
    pub async fn acf_project_status(&self, project_id: &str) -> ApiResult<ProjectStatus> {
        match self.acf_read(project_id, None).await {
            Ok((project, data)) => match acf::project_status(data, &project) {
                Ok(status) => success(status),
                Err(error) => failure(error),
            },
            Err(error) => failure(error),
        }
    }

    pub async fn acf_context_explanation(
        &self,
        project_id: &str,
        goal: &str,
    ) -> ApiResult<Explanation> {
        let goal = goal.trim();
        if goal.is_empty() || goal.len() > 2048 || goal.chars().any(char::is_control) {
            return failure(acf::error(
                ErrorCode::InvalidArgument,
                "Enter one goal of up to 2048 UTF-8 bytes.",
            ));
        }
        match self
            .acf_read(project_id, Some(goal))
            .await
            .and_then(|(_, data)| acf::explanation(data))
        {
            Ok(explanation) => success(explanation),
            Err(error) => failure(error),
        }
    }

    async fn acf_read(
        &self,
        project_id: &str,
        goal: Option<&str>,
    ) -> Result<(std::path::PathBuf, Value), ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(acf::error(
                ErrorCode::SecurityBlocked,
                "The ACF project view is currently enabled on Linux only.",
            ));
        }
        let project = self
            .repository
            .get_project(project_id)
            .map_err(|e| e.to_api_error())?
            .filter(|p| !p.hidden && !p.missing)
            .ok_or_else(|| acf::error(ErrorCode::NotFound, "Choose an available Hub project."))?;
        let root = std::fs::canonicalize(&project.path)
            .ok()
            .filter(|p| p.is_dir() && workspace_path_key(p) == project.path_key)
            .ok_or_else(|| {
                acf::error(
                    ErrorCode::PathInvalid,
                    "The project path changed or is unavailable. Review the workspace first.",
                )
            })?;
        const INSTALL: &str =
            "An approved ACF installation is required. Check Agent Context Forge in CLI Tools.";
        let executable = self.healthy_tool_executable("acf", INSTALL)?;
        if std::fs::canonicalize(&executable).ok().as_deref() != Some(executable.as_path()) {
            return Err(acf::error(ErrorCode::DependencyMissing, INSTALL));
        }
        let command = if goal.is_some() {
            "context explain"
        } else {
            "status"
        };
        let (exit, metadata) = self
            .run_acf(&executable, vec!["capabilities".into()])
            .await?;
        let capabilities = acf::capabilities(metadata, exit)?;
        if !capabilities.commands.iter().any(|c| c.name == command) {
            return Err(acf::error(
                ErrorCode::ProtocolMismatch,
                "ACF does not advertise this offline read-only operation.",
            ));
        }
        let mut args: Vec<OsString> = vec!["--project".into(), root.as_os_str().into()];
        match goal {
            Some(goal) => args.extend([
                "context".into(),
                "explain".into(),
                format!("--goal={goal}").into(),
            ]),
            None => args.push("status".into()),
        }
        let (exit, response) = self.run_acf(&executable, args).await?;
        let (version, data) = acf::envelope(response, exit)?;
        if version != capabilities.tool_version {
            return Err(acf::error(
                ErrorCode::ProtocolMismatch,
                "ACF changed during the read. Check CLI Tools and try again.",
            ));
        }
        Ok((root, data))
    }

    async fn run_acf(
        &self,
        executable: &Path,
        mut args: Vec<OsString>,
    ) -> Result<(Option<i32>, Value), ApiError> {
        args.extend(["--json".into(), "--non-interactive".into()]);
        let mut request = ProcessRequest::new(executable.to_owned(), Uuid::new_v4());
        request.args = args;
        request.timeout = Duration::from_secs(12);
        request.stdout_limit = 512 * 1024;
        request.stderr_limit = 32 * 1024;
        // Preserve only ACF's storage selectors and HOME so GUI and CLI share
        // the same mount. No general environment, credentials, or proxy settings.
        for key in [
            "HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "ACF_DATA_HOME",
            "ACF_CACHE_HOME",
        ] {
            if let Some(path) = std::env::var_os(key) {
                request.env_allowlist.insert(key.into(), path);
            }
        }
        let output = self
            .process_runner
            .run(request, None)
            .await
            .map_err(|err| acf::error(err.code, "ACF did not return a valid bounded response."))?;
        Ok((
            output.exit_code,
            output.json.ok_or_else(|| {
                acf::error(ErrorCode::MalformedOutput, "ACF returned no JSON response.")
            })?,
        ))
    }
}
