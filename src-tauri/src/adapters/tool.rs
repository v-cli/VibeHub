use super::protocol::{api_error, parse_capabilities, ToolCapabilities};
use crate::error::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

/// A shell-free, read-only process request used during tool probing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRequest {
    pub executable: PathBuf,
    pub args: Vec<OsString>,
}

/// Captured output from a probe process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub type ProcessFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ProcessOutput, ApiError>> + Send + 'a>>;

/// Injectable asynchronous process boundary shared by adapters and production execution.
/// Implementations must use the caller's runtime rather than creating or blocking a runtime.
pub trait ProcessRunner: Send + Sync {
    fn run(&self, request: ProcessRequest) -> ProcessFuture<'_>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolHealth {
    Healthy,
    Missing,
    Untrusted,
    Legacy,
    Incompatible,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdapterProbe {
    pub version: Option<String>,
    pub protocol_version: Option<String>,
    pub capabilities: Option<ToolCapabilities>,
    pub health: ToolHealth,
    pub error: Option<ApiError>,
}

/// Common adapter contract for all externally discovered tools.
pub trait ToolAdapter: Send + Sync {
    fn name(&self) -> &'static str;
    fn probe_version<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<String, ApiError>> + Send + 'a>>;
    fn probe_capabilities<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<Option<ToolCapabilities>, ApiError>> + Send + 'a>>;
    fn health_check<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = AdapterProbe> + Send + 'a>>;
    fn supported_readonly_operations(&self) -> &'static [&'static str];
}

#[derive(Debug, Default)]
pub struct GitAdapter;

impl ToolAdapter for GitAdapter {
    fn name(&self) -> &'static str {
        "git"
    }

    fn probe_version<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<String, ApiError>> + Send + 'a>> {
        Box::pin(async move {
            let output = runner.run(request(executable, &["--version"])).await?;
            require_success(&output, "git version")?;
            parse_version_output(&output.stdout, "git")
        })
    }

    fn probe_capabilities<'a>(
        &'a self,
        _runner: &'a dyn ProcessRunner,
        _executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<Option<ToolCapabilities>, ApiError>> + Send + 'a>> {
        Box::pin(async { Ok(None) })
    }

    fn health_check<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = AdapterProbe> + Send + 'a>> {
        Box::pin(async move {
            match self.probe_version(runner, executable).await {
                Ok(version) => AdapterProbe {
                    version: Some(version),
                    protocol_version: None,
                    capabilities: None,
                    health: ToolHealth::Healthy,
                    error: None,
                },
                Err(error) => failed_probe(error),
            }
        })
    }

    fn supported_readonly_operations(&self) -> &'static [&'static str] {
        &["version"]
    }
}

#[derive(Debug, Default)]
pub struct GitHubCliAdapter;

impl ToolAdapter for GitHubCliAdapter {
    fn name(&self) -> &'static str {
        "gh"
    }

    fn probe_version<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<String, ApiError>> + Send + 'a>> {
        Box::pin(async move {
            let output = runner.run(request(executable, &["--version"])).await?;
            require_success(&output, "GitHub CLI version")?;
            parse_version_output(&output.stdout, "gh")
        })
    }

    fn probe_capabilities<'a>(
        &'a self,
        _runner: &'a dyn ProcessRunner,
        _executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<Option<ToolCapabilities>, ApiError>> + Send + 'a>> {
        Box::pin(async { Ok(None) })
    }

    fn health_check<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = AdapterProbe> + Send + 'a>> {
        Box::pin(async move {
            match self.probe_version(runner, executable).await {
                Ok(version) => AdapterProbe {
                    version: Some(version),
                    protocol_version: None,
                    capabilities: None,
                    health: ToolHealth::Healthy,
                    error: None,
                },
                Err(error) => failed_probe(error),
            }
        })
    }

    fn supported_readonly_operations(&self) -> &'static [&'static str] {
        &["version", "auth"]
    }
}

#[derive(Debug)]
pub struct FamilyToolAdapter {
    name: &'static str,
}

impl FamilyToolAdapter {
    pub const fn new(name: &'static str) -> Self {
        Self { name }
    }
}

impl ToolAdapter for FamilyToolAdapter {
    fn name(&self) -> &'static str {
        self.name
    }

    fn probe_version<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<String, ApiError>> + Send + 'a>> {
        Box::pin(async move {
            let flags: &[&str] = if self.name == "acf" {
                &["--version"]
            } else {
                &["--version", "--no-color"]
            };
            let output = runner.run(request(executable, flags)).await?;
            require_success(&output, "tool version")?;
            parse_version_output(&output.stdout, self.name)
        })
    }

    fn probe_capabilities<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<Option<ToolCapabilities>, ApiError>> + Send + 'a>> {
        Box::pin(async move {
            let flags: &[&str] = if self.name == "acf" {
                &["capabilities", "--json", "--non-interactive"]
            } else {
                &["capabilities", "--json", "--non-interactive", "--no-color"]
            };
            let output = runner.run(request(executable, flags)).await?;
            if self.name == "acf" {
                let value = serde_json::from_slice(&output.stdout).map_err(|_| {
                    api_error(ErrorCode::MalformedOutput, "Invalid ACF capabilities JSON.")
                })?;
                return super::acf::capabilities(value, output.exit_code).map(Some);
            }
            if output.exit_code != Some(0) || !looks_like_json(&output.stdout) {
                return Ok(None);
            }
            let capabilities = if self.name == "vr" {
                // VR's Pair/Sync/Git core speaks Protocol 2; the other tools remain v1.
                let value: serde_json::Value =
                    serde_json::from_slice(&output.stdout).map_err(|_| {
                        api_error(ErrorCode::MalformedOutput, "Invalid VR capabilities JSON.")
                    })?;
                if value
                    .get("protocolVersion")
                    .and_then(serde_json::Value::as_str)
                    != Some("2.0")
                {
                    return Err(api_error(
                        ErrorCode::ProtocolMismatch,
                        "VR Protocol 2 is required.",
                    ));
                }
                if value.get("tool").and_then(serde_json::Value::as_str) != Some("vr")
                    || value
                        .get("requestId")
                        .and_then(serde_json::Value::as_str)
                        .is_none()
                    || value.get("ok").and_then(serde_json::Value::as_bool) != Some(true)
                    || !value.get("error").is_some_and(serde_json::Value::is_null)
                {
                    return Err(api_error(
                        ErrorCode::MalformedOutput,
                        "Invalid VR capabilities envelope.",
                    ));
                }
                let data = value.get("data").cloned().ok_or_else(|| {
                    api_error(ErrorCode::MalformedOutput, "Missing VR capabilities data.")
                })?;
                let parsed: ToolCapabilities = serde_json::from_value(data).map_err(|_| {
                    api_error(
                        ErrorCode::MalformedOutput,
                        "Invalid VR capabilities schema.",
                    )
                })?;
                if parsed.protocol_version != "2.0"
                    || parsed.tool != "vr"
                    || parsed.tool_version != value["toolVersion"]
                {
                    return Err(api_error(
                        ErrorCode::ProtocolMismatch,
                        "VR capabilities envelope and data disagree.",
                    ));
                }
                parsed
            } else {
                parse_capabilities(&output.stdout)?
            };
            if capabilities.tool != self.name {
                return Err(api_error(
                    ErrorCode::MalformedOutput,
                    "The capabilities response names a different tool.",
                ));
            }
            Ok(Some(capabilities))
        })
    }

    fn health_check<'a>(
        &'a self,
        runner: &'a dyn ProcessRunner,
        executable: &'a Path,
    ) -> Pin<Box<dyn Future<Output = AdapterProbe> + Send + 'a>> {
        Box::pin(async move {
            match self.probe_capabilities(runner, executable).await {
                Ok(Some(capabilities)) => AdapterProbe {
                    version: Some(capabilities.tool_version.clone()),
                    protocol_version: Some(capabilities.protocol_version.clone()),
                    capabilities: Some(capabilities),
                    health: ToolHealth::Healthy,
                    error: None,
                },
                Ok(None) => match self.probe_version(runner, executable).await {
                    Ok(version) => AdapterProbe {
                        version: Some(version),
                        protocol_version: None,
                        capabilities: None,
                        health: ToolHealth::Legacy,
                        error: None,
                    },
                    Err(error) => failed_probe(error),
                },
                Err(error) if error.code == ErrorCode::ProtocolMismatch => {
                    let protocol_version = error
                        .details
                        .as_ref()
                        .and_then(|details| details.get("foundProtocolVersion"))
                        .and_then(serde_json::Value::as_str)
                        .map(ToOwned::to_owned);
                    AdapterProbe {
                        version: None,
                        protocol_version,
                        capabilities: None,
                        health: ToolHealth::Incompatible,
                        error: Some(error),
                    }
                }
                Err(error) => failed_probe(error),
            }
        })
    }

    fn supported_readonly_operations(&self) -> &'static [&'static str] {
        match self.name {
            "vr" => &[
                "version",
                "capabilities",
                "pair.list",
                "pair.show",
                "profile.list",
                "profile.show",
                "git.status",
                "git.plans",
                "sync.show",
                "sync.plans",
            ],
            "acf" => &super::acf::READ_OPERATIONS,
            "vc" => &["version", "capabilities", "doctor", "analyze"],
            "vs" => &["version", "capabilities", "search"],
            "vv" => &["version", "capabilities", "status", "list", "show", "diff"],
            _ => &["version", "capabilities"],
        }
    }
}

fn looks_like_json(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .ok()
        .is_some_and(|text| text.trim_start().starts_with('{'))
}

fn request(executable: &Path, args: &[&str]) -> ProcessRequest {
    ProcessRequest {
        executable: executable.to_path_buf(),
        args: args.iter().map(OsString::from).collect(),
    }
}

fn require_success(output: &ProcessOutput, operation: &str) -> Result<(), ApiError> {
    if output.exit_code == Some(0) {
        Ok(())
    } else {
        Err(api_error(
            ErrorCode::DependencyMissing,
            format!("The read-only {operation} probe failed."),
        ))
    }
}

fn parse_version_output(bytes: &[u8], expected_name: &str) -> Result<String, ApiError> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        api_error(
            ErrorCode::MalformedOutput,
            "Version output was not valid UTF-8.",
        )
    })?;
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let lower_line = line.to_ascii_lowercase();
    let identifies_tool = match expected_name {
        "vv" => lower_line.contains("vv") || lower_line.contains("vibeversion"),
        "vr" => lower_line.contains("vr") || lower_line.contains("viberemote"),
        "vc" => lower_line.contains("vc") || lower_line.contains("vibecommand"),
        "vs" => lower_line.contains("vs") || lower_line.contains("vibesearch"),
        name => lower_line.contains(name),
    };
    if line.is_empty() || !identifies_tool {
        return Err(api_error(
            ErrorCode::MalformedOutput,
            "Version output did not identify the expected tool.",
        ));
    }
    line.split_whitespace()
        .map(|token| {
            token
                .trim_start_matches('v')
                .trim_matches(|c: char| c == ',' || c == ';')
        })
        .find(|token| {
            let mut parts = token.split('.');
            parts
                .next()
                .is_some_and(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
                && parts.next().is_some_and(|part| {
                    !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())
                })
        })
        .map(ToOwned::to_owned)
        .ok_or_else(|| api_error(ErrorCode::MalformedOutput, "No version number was found."))
}

fn failed_probe(error: ApiError) -> AdapterProbe {
    AdapterProbe {
        version: None,
        protocol_version: None,
        capabilities: None,
        health: ToolHealth::Error,
        error: Some(error),
    }
}
