use super::{api_error, failure, success, AppState};
use crate::{
    adapters::protocol::{parse_capabilities, parse_result},
    domain::ApiResult,
    error::{ApiError, ErrorCode},
    services::process_runner::{ProcessRequest, ProcessRunner},
};
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, path::Path, time::Duration};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VcAssessment {
    summary: String,
    risk: Risk,
    impact: Vec<String>,
    alternatives: Vec<serde_json::Value>,
    source: Source,
    executed: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Risk {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    LocalHeuristic,
}

impl AppState {
    pub async fn analyze_vc_command(&self, command: &str) -> ApiResult<VcAssessment> {
        match self.analyze_vc(command).await {
            Ok(result) => success(result),
            Err(error) => failure(error),
        }
    }

    async fn analyze_vc(&self, command: &str) -> Result<VcAssessment, ApiError> {
        if command.trim().is_empty()
            || command.len() > 8192
            || command.chars().any(char::is_control)
        {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "Enter one non-empty command (at most 8192 UTF-8 bytes).",
                false,
            ));
        }
        let hint = "An approved VibeCommand installation is required. Refresh VC in CLI Tools.";
        let binary = self.healthy_tool_executable("vc", hint)?;
        if std::fs::canonicalize(&binary).ok().as_deref() != Some(binary.as_path()) {
            return Err(api_error(ErrorCode::DependencyMissing, hint, false));
        }
        let (id, probe) = self
            .run_vc_analysis_cli(&binary, &["capabilities".into()])
            .await?;
        let envelope = parse_result(&probe.stdout)?;
        if envelope.request_id != id || !envelope.ok || probe.exit_code != Some(0) {
            return Err(invalid_response());
        }
        let capabilities = parse_capabilities(&probe.stdout)?;
        let mut operations = capabilities
            .commands
            .iter()
            .filter(|spec| spec.name == "analyze");
        if capabilities.tool != "vc"
            || !operations.next().is_some_and(|spec| {
                spec.read_only
                    && spec.extensions.get("requiresNetwork")
                        == Some(&serde_json::Value::Bool(false))
            })
            || operations.next().is_some()
        {
            return Err(api_error(
                ErrorCode::ProtocolMismatch,
                "Installed VC lacks offline analyze support. No command or provider was invoked.",
                false,
            ));
        }
        let (id, output) = self
            .run_vc_analysis_cli(&binary, &["analyze".into(), "--".into(), command.into()])
            .await?;
        let envelope = parse_result(&output.stdout)?;
        if envelope.tool != "vc"
            || envelope.tool_version != capabilities.tool_version
            || envelope.request_id != id
        {
            return Err(invalid_response());
        }
        if !envelope.ok || output.exit_code != Some(0) {
            return Err(api_error(
                ErrorCode::MalformedOutput,
                "VC could not complete its offline assessment.",
                false,
            ));
        }
        let data: VcAssessment =
            serde_json::from_value(envelope.data.ok_or_else(invalid_response)?)
                .map_err(|_| invalid_response())?;
        if data.executed || !data.alternatives.is_empty() {
            return Err(invalid_response());
        }
        Ok(data)
    }

    async fn run_vc_analysis_cli(
        &self,
        binary: &Path,
        tail: &[OsString],
    ) -> Result<(String, crate::services::process_runner::ProcessOutput), ApiError> {
        let id = Uuid::new_v4();
        let mut request = ProcessRequest::new(binary.to_owned(), id);
        request.args = vec![
            "--json".into(),
            "--non-interactive".into(),
            "--request-id".into(),
            id.to_string().into(),
        ];
        request.args.extend_from_slice(tail);
        request.timeout = Duration::from_secs(8);
        request.stdout_limit = 64 * 1024;
        request.stderr_limit = 8 * 1024;
        let output = self
            .process_runner
            .run(request, None)
            .await
            .map_err(|err| {
                api_error(
                    err.code,
                    "VC did not return a valid bounded response.",
                    false,
                )
            })?;
        Ok((id.to_string(), output))
    }
}

fn invalid_response() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VC returned an invalid offline assessment.",
        false,
    )
}
