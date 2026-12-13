use crate::adapters::protocol::ToolCapabilities;
use crate::adapters::tool::{
    FamilyToolAdapter, GitAdapter, GitHubCliAdapter, ProcessRunner, ToolAdapter, ToolHealth,
};
use crate::error::ApiError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const TOOL_NAMES: [&str; 7] = ["git", "gh", "vv", "vr", "vc", "vs", "acf"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateSource {
    ExplicitConfig,
    KnownLocation,
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCandidate {
    pub executable_path: PathBuf,
    pub source: CandidateSource,
    pub trusted: bool,
}

/// Discovery inputs. Explicit config has priority over known locations, then PATH.
#[derive(Debug, Clone, Default)]
pub struct DiscoveryConfig {
    pub explicit: BTreeMap<String, Vec<PathBuf>>,
    pub known_locations: BTreeMap<String, Vec<PathBuf>>,
    pub path_entries: Vec<PathBuf>,
    /// Canonical PATH executables the user has explicitly trusted.
    pub trusted_paths: BTreeSet<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInstallation {
    pub tool_name: String,
    pub executable_path: Option<PathBuf>,
    pub version: Option<String>,
    pub protocol_version: Option<String>,
    pub capabilities: Option<ToolCapabilities>,
    pub health_status: ToolHealth,
    pub last_checked_at: u64,
    pub candidates: Vec<ToolCandidate>,
    pub selection_reason: String,
    pub error: Option<ApiError>,
}

pub struct ToolRegistry<'a> {
    runner: &'a dyn ProcessRunner,
    discovery: DiscoveryConfig,
}

impl<'a> ToolRegistry<'a> {
    pub fn new(runner: &'a dyn ProcessRunner, discovery: DiscoveryConfig) -> Self {
        Self { runner, discovery }
    }

    pub async fn refresh(&self) -> Vec<ToolInstallation> {
        let mut tools = Vec::with_capacity(TOOL_NAMES.len());
        for tool_name in TOOL_NAMES {
            tools.push(self.refresh_tool(tool_name).await);
        }
        tools
    }

    pub async fn refresh_tool(&self, tool_name: &str) -> ToolInstallation {
        let checked_at = now_millis();
        let candidates = self.discover(tool_name);
        let top_priority = candidates.first().map(|candidate| candidate.source);
        let preferred: Vec<&ToolCandidate> = candidates
            .iter()
            .filter(|candidate| Some(candidate.source) == top_priority)
            .collect();

        if candidates.is_empty() {
            return ToolInstallation {
                tool_name: tool_name.to_owned(),
                executable_path: None,
                version: None,
                protocol_version: None,
                capabilities: None,
                health_status: ToolHealth::Missing,
                last_checked_at: checked_at,
                candidates,
                selection_reason: "No executable candidate was found.".to_owned(),
                error: None,
            };
        }
        if preferred.len() != 1 {
            return ToolInstallation {
                tool_name: tool_name.to_owned(),
                executable_path: None,
                version: None,
                protocol_version: None,
                capabilities: None,
                health_status: ToolHealth::Untrusted,
                last_checked_at: checked_at,
                candidates,
                selection_reason:
                    "Multiple candidates have equal priority; user selection is required."
                        .to_owned(),
                error: None,
            };
        }

        let selected = (*preferred[0]).clone();
        if !selected.trusted {
            return ToolInstallation {
                tool_name: tool_name.to_owned(),
                executable_path: None,
                version: None,
                protocol_version: None,
                capabilities: None,
                health_status: ToolHealth::Untrusted,
                last_checked_at: checked_at,
                candidates,
                selection_reason:
                    "The executable candidate must be explicitly trusted before it can run."
                        .to_owned(),
                error: None,
            };
        }
        let adapter: Box<dyn ToolAdapter> = match tool_name {
            "git" => Box::<GitAdapter>::default(),
            "gh" => Box::<GitHubCliAdapter>::default(),
            "vv" => Box::new(FamilyToolAdapter::new("vv")),
            "vr" => Box::new(FamilyToolAdapter::new("vr")),
            "vc" => Box::new(FamilyToolAdapter::new("vc")),
            "acf" => Box::new(FamilyToolAdapter::new("acf")),
            "vs" => Box::new(FamilyToolAdapter::new("vs")),
            _ => {
                return ToolInstallation {
                    tool_name: tool_name.to_owned(),
                    executable_path: None,
                    version: None,
                    protocol_version: None,
                    capabilities: None,
                    health_status: ToolHealth::Missing,
                    last_checked_at: checked_at,
                    candidates,
                    selection_reason: "No adapter is registered for this tool.".to_owned(),
                    error: None,
                }
            }
        };
        let probe = adapter
            .health_check(self.runner, &selected.executable_path)
            .await;
        let health = probe.health;
        ToolInstallation {
            tool_name: tool_name.to_owned(),
            executable_path: Some(selected.executable_path.clone()),
            version: probe.version,
            protocol_version: probe.protocol_version,
            capabilities: probe.capabilities,
            health_status: health,
            last_checked_at: checked_at,
            candidates,
            selection_reason: match selected.source {
                CandidateSource::ExplicitConfig => "Selected explicit user configuration.",
                CandidateSource::KnownLocation => "Selected the only known-location candidate.",
                CandidateSource::Path if selected.trusted => {
                    "Selected a user-trusted PATH candidate."
                }
                CandidateSource::Path => "Selected an explicitly trusted PATH candidate.",
            }
            .to_owned(),
            error: probe.error.map(redact_api_error),
        }
    }

    pub fn discover(&self, tool_name: &str) -> Vec<ToolCandidate> {
        discover_candidates(&self.discovery, tool_name)
    }
}

/// Inspect executable locations only. Never starts a process or updates the inventory.
pub(crate) fn discover_candidates(
    discovery: &DiscoveryConfig,
    tool_name: &str,
) -> Vec<ToolCandidate> {
    let mut found: BTreeMap<PathBuf, ToolCandidate> = BTreeMap::new();
    add_configured_candidates(
        &mut found,
        discovery.explicit.get(tool_name),
        CandidateSource::ExplicitConfig,
        true,
    );
    add_configured_candidates(
        &mut found,
        discovery.known_locations.get(tool_name),
        CandidateSource::KnownLocation,
        true,
    );
    for directory in &discovery.path_entries {
        for file_name in executable_names(tool_name) {
            let candidate = directory.join(file_name);
            if let Some(canonical) = canonical_executable(&candidate) {
                let trusted = discovery
                    .trusted_paths
                    .iter()
                    .filter_map(|path| canonical_executable(path))
                    .any(|path| path == canonical);
                found.entry(canonical.clone()).or_insert(ToolCandidate {
                    executable_path: canonical,
                    source: CandidateSource::Path,
                    trusted,
                });
            }
        }
    }
    let mut candidates: Vec<_> = found.into_values().collect();
    candidates.sort_by(|left, right| {
        left.source
            .cmp(&right.source)
            .then_with(|| left.executable_path.cmp(&right.executable_path))
    });
    candidates
}

fn add_configured_candidates(
    found: &mut BTreeMap<PathBuf, ToolCandidate>,
    paths: Option<&Vec<PathBuf>>,
    source: CandidateSource,
    trusted: bool,
) {
    for path in paths.into_iter().flatten() {
        if let Some(canonical) = canonical_executable(path) {
            found.entry(canonical.clone()).or_insert(ToolCandidate {
                executable_path: canonical,
                source,
                trusted,
            });
        }
    }
}

fn executable_names(tool_name: &str) -> Vec<String> {
    if cfg!(windows) {
        // Batch files require a command interpreter and are intentionally excluded.
        vec![format!("{tool_name}.exe")]
    } else {
        vec![tool_name.to_owned()]
    }
}

fn canonical_executable(path: &Path) -> Option<PathBuf> {
    if !path.is_file() {
        return None;
    }
    fs::canonicalize(path)
        .ok()
        .filter(|path| path.is_absolute())
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn redact_api_error(mut error: ApiError) -> ApiError {
    error.message = redact_sensitive(&error.message);
    if let Some(details) = &mut error.details {
        for value in details.values_mut() {
            if let Some(text) = value.as_str() {
                *value = serde_json::Value::String(redact_sensitive(text));
            }
        }
    }
    error
}

/// Removes URL user-info and common credential assignments before persistence or display.
pub fn redact_sensitive(input: &str) -> String {
    input
        .split_whitespace()
        .map(redact_token)
        .collect::<Vec<_>>()
        .join(" ")
}

fn redact_token(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    if [
        "token=",
        "password=",
        "passwd=",
        "authorization=",
        "bearer=",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        let separator = token.find('=').unwrap_or(token.len());
        return format!("{}=***", &token[..separator]);
    }
    if let Some(scheme_end) = token.find("://") {
        let authority_start = scheme_end + 3;
        if let Some(relative_at) = token[authority_start..].find('@') {
            let at = authority_start + relative_at;
            return format!("{}***{}", &token[..authority_start], &token[at..]);
        }
    }
    token.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::tool::{ProcessOutput, ProcessRequest};
    use crate::error::{ApiError, ErrorCode};
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct MockRunner {
        outputs: Mutex<VecDeque<Result<ProcessOutput, ApiError>>>,
        requests: Mutex<Vec<ProcessRequest>>,
    }

    impl MockRunner {
        fn new(outputs: Vec<Result<ProcessOutput, ApiError>>) -> Self {
            Self {
                outputs: Mutex::new(outputs.into()),
                requests: Mutex::new(Vec::new()),
            }
        }
    }

    impl ProcessRunner for MockRunner {
        fn run(&self, request: ProcessRequest) -> crate::adapters::tool::ProcessFuture<'_> {
            self.requests.lock().unwrap().push(request);
            let output = self
                .outputs
                .lock()
                .unwrap()
                .pop_front()
                .expect("mock output");
            Box::pin(async move { output })
        }
    }

    fn output(exit_code: i32, stdout: &[u8]) -> Result<ProcessOutput, ApiError> {
        Ok(ProcessOutput {
            exit_code: Some(exit_code),
            stdout: stdout.to_vec(),
            stderr: Vec::new(),
        })
    }

    fn fixture_executable(root: &Path, relative: &str) -> PathBuf {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"fixture").unwrap();
        path
    }

    fn temp_root(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "vibegui-tool-registry-{label}-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[tokio::test]
    async fn reports_missing_without_running_a_process() {
        let runner = MockRunner::new(vec![]);
        let registry = ToolRegistry::new(&runner, DiscoveryConfig::default());
        let tool = registry.refresh_tool("vv").await;
        assert_eq!(tool.health_status, ToolHealth::Missing);
        assert!(runner.requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn equal_priority_candidates_require_user_selection() {
        let root = temp_root("ambiguous");
        let first = fixture_executable(&root, "one/vv");
        let second = fixture_executable(&root, "two/vv");
        let mut discovery = DiscoveryConfig::default();
        discovery.explicit.insert("vv".into(), vec![first, second]);
        let runner = MockRunner::new(vec![]);
        let tool = ToolRegistry::new(&runner, discovery)
            .refresh_tool("vv")
            .await;
        assert_eq!(tool.health_status, ToolHealth::Untrusted);
        assert_eq!(tool.candidates.len(), 2);
        assert!(tool.executable_path.is_none());
        fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn valid_protocol_and_unicode_path_are_healthy() {
        let root = temp_root("unicode");
        let executable = fixture_executable(&root, "tool directory/vr");
        let mut discovery = DiscoveryConfig::default();
        discovery.explicit.insert("vr".into(), vec![executable]);
        let capabilities = include_bytes!("../../tests/fixtures/protocol/vr-capabilities-v2.json");
        let runner = MockRunner::new(vec![output(0, capabilities)]);
        let tool = ToolRegistry::new(&runner, discovery)
            .refresh_tool("vr")
            .await;
        assert_eq!(tool.health_status, ToolHealth::Healthy);
        assert_eq!(tool.version.as_deref(), Some("0.2.0"));
        assert!(tool.executable_path.unwrap().is_absolute());
        fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn vr_rejects_a_capabilities_envelope_with_mismatched_data() {
        let root = temp_root("invalid-vr-envelope");
        let executable = fixture_executable(&root, "vr");
        let mut discovery = DiscoveryConfig::default();
        discovery.explicit.insert("vr".into(), vec![executable]);
        let mut capabilities: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../tests/fixtures/protocol/vr-capabilities-v2.json"
        ))
        .unwrap();
        capabilities["data"]["toolVersion"] = serde_json::json!("unexpected");
        let response = serde_json::to_vec(&capabilities).unwrap();
        let runner = MockRunner::new(vec![output(0, &response)]);
        let tool = ToolRegistry::new(&runner, discovery)
            .refresh_tool("vr")
            .await;
        assert_eq!(tool.health_status, ToolHealth::Incompatible);
        fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn family_tool_falls_back_to_explicit_legacy_version() {
        let root = temp_root("legacy");
        let executable = fixture_executable(&root, "vv");
        let mut discovery = DiscoveryConfig::default();
        discovery.explicit.insert("vv".into(), vec![executable]);
        let runner = MockRunner::new(vec![output(9, b""), output(0, b"vv 0.8.1\n")]);
        let tool = ToolRegistry::new(&runner, discovery)
            .refresh_tool("vv")
            .await;
        assert_eq!(tool.health_status, ToolHealth::Legacy);
        assert_eq!(tool.version.as_deref(), Some("0.8.1"));
        fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn family_tool_treats_non_json_capabilities_output_as_legacy() {
        let root = temp_root("legacy-non-json");
        let executable = fixture_executable(&root, "vv");
        let mut discovery = DiscoveryConfig::default();
        discovery.explicit.insert("vv".into(), vec![executable]);
        let runner = MockRunner::new(vec![
            output(0, b"AI assistant response, not protocol JSON\n"),
            output(0, b"vv 0.1.1\n"),
        ]);
        let tool = ToolRegistry::new(&runner, discovery)
            .refresh_tool("vv")
            .await;
        assert_eq!(tool.health_status, ToolHealth::Legacy);
        assert_eq!(tool.version.as_deref(), Some("0.1.1"));
        fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn incompatible_and_decorated_outputs_do_not_become_legacy() {
        for (label, fixture, expected) in [
            (
                "mismatch",
                include_bytes!("../../tests/fixtures/protocol/protocol-mismatch.json").as_slice(),
                ToolHealth::Error,
            ),
            (
                "malformed-json",
                b"{\"protocolVersion\":\"1.0\"}".as_slice(),
                ToolHealth::Incompatible,
            ),
        ] {
            let root = temp_root(label);
            let executable = fixture_executable(&root, "vr");
            let mut discovery = DiscoveryConfig::default();
            discovery.explicit.insert("vr".into(), vec![executable]);
            let runner = MockRunner::new(vec![output(0, fixture)]);
            let tool = ToolRegistry::new(&runner, discovery)
                .refresh_tool("vr")
                .await;
            assert_eq!(tool.health_status, expected);
            // A Protocol 2 result envelope is not a capabilities document.
            assert_eq!(runner.requests.lock().unwrap().len(), 1);
            fs::remove_dir_all(root).ok();
        }
    }

    #[tokio::test]
    async fn untrusted_path_candidate_is_never_executed() {
        let root = temp_root("path");
        fixture_executable(&root, if cfg!(windows) { "git.exe" } else { "git" });
        let discovery = DiscoveryConfig {
            path_entries: vec![root.clone()],
            ..DiscoveryConfig::default()
        };
        let runner = MockRunner::new(vec![output(0, b"git version 2.45.1\n")]);
        let tool = ToolRegistry::new(&runner, discovery)
            .refresh_tool("git")
            .await;
        assert_eq!(tool.health_status, ToolHealth::Untrusted);
        assert!(tool.version.is_none());
        assert!(tool.executable_path.is_none());
        assert!(runner.requests.lock().unwrap().is_empty());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn credentials_are_redacted() {
        let value =
            "remote https://alice:secret@example.com/repo.git token=ghp_secret password=hunter2";
        let redacted = redact_sensitive(value);
        assert!(!redacted.contains("alice"));
        assert!(!redacted.contains("secret"));
        assert!(!redacted.contains("hunter2"));
        assert!(redacted.contains("https://***@example.com/repo.git"));
    }

    #[tokio::test]
    async fn adapter_errors_keep_stable_codes() {
        let root = temp_root("error");
        let executable = fixture_executable(&root, "git");
        let mut discovery = DiscoveryConfig::default();
        discovery.explicit.insert("git".into(), vec![executable]);
        let runner = MockRunner::new(vec![Err(ApiError {
            code: ErrorCode::ProcessTimeout,
            message: "probe timed out".into(),
            retryable: true,
            details: None,
        })]);
        let tool = ToolRegistry::new(&runner, discovery)
            .refresh_tool("git")
            .await;
        assert_eq!(tool.health_status, ToolHealth::Error);
        assert_eq!(tool.error.unwrap().code, ErrorCode::ProcessTimeout);
        fs::remove_dir_all(root).ok();
    }
}
