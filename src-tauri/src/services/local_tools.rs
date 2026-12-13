//! Local, session-approved JSON-in / JSON-out descriptors. Legacy manifest v1
//! remains descriptive; this intentionally narrow format is not a sandbox.
use crate::error::{ApiError, ErrorCode};
use crate::services::process_runner::{
    ProcessRequest, ProcessRunner, StreamMode, TokioProcessRunner,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use uuid::Uuid;

const FILE_LIMIT: u64 = 1024 * 1024;
const MANIFEST_LIMIT: u64 = 32 * 1024;
const BINARY_LIMIT: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Descriptor {
    schema_version: u32,
    id: String,
    label: String,
    executable: PathBuf,
    version_args: Vec<String>,
    accepted_versions: Vec<String>,
    operations: Vec<Operation>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Operation {
    id: String,
    label: String,
    args: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolView {
    descriptor: Descriptor,
    manifest_digest: String,
    enabled: bool,
    version: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    directory: PathBuf,
    supported: bool,
    tools: Vec<ToolView>,
    issues: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnableRequest {
    pub tool_id: String,
    pub manifest_digest: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunRequest {
    pub tool_id: String,
    pub operation_id: String,
    pub manifest_digest: String,
    pub input_path: PathBuf,
}

#[derive(Clone)]
struct Approval {
    manifest: blake3::Hash,
    binary: blake3::Hash,
    version: String,
}

type Manifests = BTreeMap<String, (Descriptor, blake3::Hash)>;

pub(crate) struct LocalTools {
    directory: PathBuf,
    approvals: Mutex<HashMap<String, Approval>>,
    // Do not allow concurrent probes/runs to overwhelm the process runner.
    execution: tokio::sync::Semaphore,
}

impl LocalTools {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            approvals: Mutex::new(HashMap::new()),
            execution: tokio::sync::Semaphore::new(1),
        }
    }

    pub fn inventory(&self) -> Result<Inventory, ApiError> {
        let supported = cfg!(target_os = "linux");
        let (manifests, issues) = if supported {
            self.scan()?
        } else {
            (BTreeMap::new(), vec![])
        };
        let mut approvals = self.approvals.lock().expect("local tool approvals");
        approvals.retain(|id, a| {
            manifests
                .get(id)
                .is_some_and(|(_, digest)| *digest == a.manifest)
        });
        let tools = manifests
            .into_iter()
            .map(|(id, (descriptor, digest))| {
                let approval = approvals.get(&id).filter(|a| a.manifest == digest);
                ToolView {
                    descriptor,
                    manifest_digest: digest.to_hex().to_string(),
                    enabled: approval.is_some(),
                    version: approval.map(|a| a.version.clone()),
                }
            })
            .collect();
        Ok(Inventory {
            directory: self.directory.clone(),
            supported,
            tools,
            issues,
        })
    }

    pub(crate) fn proposal_catalog(
        &self,
    ) -> Result<Vec<super::proposals::LocalCandidate>, ApiError> {
        use super::proposals::{Candidate, LocalCandidate};
        Ok(self
            .inventory()?
            .tools
            .into_iter()
            .filter(|tool| tool.enabled)
            .flat_map(|tool| {
                let id = tool.descriptor.id;
                let digest = tool.manifest_digest;
                tool.descriptor
                    .operations
                    .into_iter()
                    .map(move |op| LocalCandidate {
                        summary: Candidate {
                            tool_id: id.clone(),
                            operation_id: op.id,
                            label: op.label,
                        },
                        manifest_digest: digest.clone(),
                    })
            })
            .collect())
    }

    pub async fn review(
        &self,
        request: &EnableRequest,
    ) -> Result<(String, blake3::Hash), ApiError> {
        let _lease = self.lease()?;
        let (descriptor, digest) = self.get(&request.tool_id)?;
        if digest.to_hex().as_str() != request.manifest_digest {
            return Err(error(
                ErrorCode::Conflict,
                "The descriptor changed; review it again.",
            ));
        }
        let args: BTreeMap<_, _> = descriptor
            .operations
            .iter()
            .map(|op| (&op.id, &op.args))
            .collect();
        let binary = digest_binary(descriptor.executable.clone()).await?;
        Ok((format!("Enable {} for this session?\n\nProgram: {}\nVersion probe: --version\nFixed operation arguments: {}\n\nThis runs a local program with your account's permissions. Hub does not sandbox it.", descriptor.id, descriptor.executable.display(), serde_json::json!(args)), binary))
    }

    pub async fn enable(
        &self,
        runner: &TokioProcessRunner,
        request: EnableRequest,
        reviewed_binary: blake3::Hash,
    ) -> Result<Inventory, ApiError> {
        let _lease = self.lease()?;
        self.disable(&request.tool_id);
        let (descriptor, manifest) = self.get(&request.tool_id)?;
        if manifest.to_hex().as_str() != request.manifest_digest {
            return Err(error(
                ErrorCode::Conflict,
                "The descriptor changed; review it again.",
            ));
        }
        let executable = descriptor.executable.clone();
        let binary = digest_binary(executable.clone()).await?;
        if binary != reviewed_binary {
            return Err(error(
                ErrorCode::Conflict,
                "The executable changed; review it again.",
            ));
        }
        let mut probe = process(&executable, &descriptor.version_args);
        probe.stream_mode = StreamMode::RawText;
        probe.stdout_limit = 4096;
        let result = runner.run(probe, None).await.map_err(process_error)?;
        let version = std::str::from_utf8(&result.stdout).ok().map(str::trim);
        let version = version
            .filter(|v| {
                result.exit_code == Some(0)
                    && descriptor
                        .accepted_versions
                        .iter()
                        .any(|expected| expected == v)
            })
            .ok_or_else(|| {
                error(
                    ErrorCode::ProtocolMismatch,
                    "The tool version is not accepted by this descriptor.",
                )
            })?
            .to_owned();
        if digest_binary(executable).await? != binary || self.get(&request.tool_id)?.1 != manifest {
            return Err(error(
                ErrorCode::Conflict,
                "The program or descriptor changed during approval.",
            ));
        }
        self.approvals.lock().expect("local tool approvals").insert(
            request.tool_id,
            Approval {
                manifest,
                binary,
                version,
            },
        );
        self.inventory()
    }

    pub fn disable(&self, id: &str) {
        self.approvals
            .lock()
            .expect("local tool approvals")
            .remove(id);
    }

    pub fn operation_label(
        &self,
        tool_id: &str,
        operation_id: &str,
        expected_digest: &str,
    ) -> Result<String, ApiError> {
        let (descriptor, manifest) = self.get(tool_id)?;
        if manifest.to_hex().as_str() != expected_digest {
            return Err(error(
                ErrorCode::Conflict,
                "The descriptor changed; review it again.",
            ));
        }
        if !self
            .approvals
            .lock()
            .expect("local tool approvals")
            .get(tool_id)
            .is_some_and(|approval| approval.manifest == manifest)
        {
            return Err(not_enabled());
        }
        let operation = descriptor
            .operations
            .iter()
            .find(|op| op.id == operation_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "The declared operation was not found."))?;
        Ok(format!(
            "VibeHub: choose JSON for {} / {}",
            descriptor.id, operation.label
        ))
    }

    pub async fn run(
        &self,
        runner: &TokioProcessRunner,
        request: RunRequest,
    ) -> Result<Value, ApiError> {
        let _lease = self.lease()?;
        let (descriptor, manifest) = self.get(&request.tool_id)?;
        if manifest.to_hex().as_str() != request.manifest_digest {
            return Err(error(
                ErrorCode::Conflict,
                "The descriptor changed; review it again.",
            ));
        }
        let approval = self
            .approvals
            .lock()
            .expect("local tool approvals")
            .get(&request.tool_id)
            .cloned()
            .filter(|a| a.manifest == manifest)
            .ok_or_else(not_enabled)?;
        let operation = descriptor
            .operations
            .iter()
            .find(|op| op.id == request.operation_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "The declared operation was not found."))?;
        let input = blocking(move || {
            if !request.input_path.is_absolute() {
                return Err(error(
                    ErrorCode::PathInvalid,
                    "Choose an absolute local JSON file.",
                ));
            }
            let bytes = read_file(&request.input_path, FILE_LIMIT)?;
            serde_json::from_slice::<Value>(&bytes).map_err(|_| {
                error(
                    ErrorCode::InvalidArgument,
                    "Choose a file containing one valid JSON value.",
                )
            })?;
            Ok(bytes)
        })
        .await?;
        let binary = digest_binary(descriptor.executable.clone()).await?;
        if approval.binary != binary || self.get(&descriptor.id)?.1 != manifest {
            self.disable(&descriptor.id);
            return Err(error(
                ErrorCode::Conflict,
                "The program or descriptor changed; review it again.",
            ));
        }
        if !self
            .approvals
            .lock()
            .expect("local tool approvals")
            .contains_key(&descriptor.id)
        {
            return Err(not_enabled());
        }
        let mut call = process(&descriptor.executable, &operation.args);
        call.stdin_bytes = Some(input);
        let result = runner.run(call, None).await.map_err(process_error)?;
        if result.exit_code != Some(0) {
            return Err(error(
                ErrorCode::InvalidArgument,
                "The local tool could not complete the selected operation.",
            ));
        }
        result.json.ok_or_else(|| {
            error(
                ErrorCode::MalformedOutput,
                "The local tool returned no JSON result.",
            )
        })
    }

    fn lease(&self) -> Result<tokio::sync::SemaphorePermit<'_>, ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "Local tool descriptors are currently enabled on Linux only.",
            ));
        }
        self.execution.try_acquire().map_err(|_| {
            error(
                ErrorCode::Conflict,
                "A local tool operation is already running.",
            )
        })
    }

    fn get(&self, id: &str) -> Result<(Descriptor, blake3::Hash), ApiError> {
        self.scan()?.0.remove(id).ok_or_else(|| {
            error(
                ErrorCode::NotFound,
                "The local descriptor was not found or is invalid.",
            )
        })
    }

    fn scan(&self) -> Result<(Manifests, Vec<String>), ApiError> {
        match fs::symlink_metadata(&self.directory) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((BTreeMap::new(), vec![]))
            }
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            _ => {
                return Err(error(
                    ErrorCode::PathInvalid,
                    "Local tool directory must be an ordinary directory.",
                ))
            }
        }
        let entries = fs::read_dir(&self.directory)
            .map_err(|_| error(ErrorCode::IoError, "Cannot read the local tool directory."))?;
        let mut manifests = BTreeMap::new();
        let mut issues = vec![];
        for (index, entry) in entries.enumerate().take(65) {
            if index >= 64 {
                return Err(error(
                    ErrorCode::OutputLimitExceeded,
                    "Local tool directory exceeds 64 entries.",
                ));
            }
            let entry = entry.map_err(|_| {
                error(
                    ErrorCode::IoError,
                    "Cannot inspect a local tool descriptor.",
                )
            })?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|id| valid_id(id));
            let parsed = read_file(&path, MANIFEST_LIMIT).ok().and_then(|bytes| {
                let config: Descriptor = serde_json::from_slice(&bytes).ok()?;
                (Some(config.id.as_str()) == name && valid_descriptor(&config))
                    .then(|| (config, blake3::hash(&bytes)))
            });
            if let Some((config, digest)) = parsed {
                manifests.insert(config.id.clone(), (config, digest));
            } else {
                issues.push(format!(
                    "Invalid local descriptor: {}",
                    name.unwrap_or("unsupported filename")
                ));
            }
        }
        Ok((manifests, issues))
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn clean_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn valid_descriptor(d: &Descriptor) -> bool {
    let args = |args: &[String]| args.len() <= 16 && args.iter().all(|arg| clean_text(arg, 1024));
    let mut ids = std::collections::BTreeSet::new();
    let total_args = d
        .operations
        .iter()
        .flat_map(|op| &op.args)
        .map(String::len)
        .sum::<usize>();
    d.schema_version == 1
        && total_args <= 3000
        && d.executable.is_absolute()
        && d.executable.to_str().is_some_and(|p| clean_text(p, 4096))
        && clean_text(&d.label, 120)
        && d.version_args == ["--version"]
        && (1..=8).contains(&d.accepted_versions.len())
        && d.accepted_versions
            .iter()
            .all(|v| clean_text(v, 120) && v == v.trim())
        && (1..=8).contains(&d.operations.len())
        && d.operations.iter().all(|op| {
            valid_id(&op.id) && ids.insert(&op.id) && clean_text(&op.label, 120) && args(&op.args)
        })
}

fn ordinary_file(path: &Path) -> Result<fs::File, ApiError> {
    let fail = || {
        error(
            ErrorCode::PathInvalid,
            "Expected an accessible ordinary local file, not a link or special file.",
        )
    };
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| fail())?;
    if !file.metadata().map_err(|_| fail())?.is_file() {
        return Err(fail());
    }
    Ok(file)
}

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>, ApiError> {
    let mut out = Vec::new();
    ordinary_file(path)?
        .take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|_| error(ErrorCode::IoError, "Cannot read the selected local file."))?;
    if out.len() as u64 > limit {
        return Err(error(
            ErrorCode::OutputLimitExceeded,
            "The local file exceeds its byte limit.",
        ));
    }
    Ok(out)
}

async fn digest_binary(path: PathBuf) -> Result<blake3::Hash, ApiError> {
    blocking(move || {
        let canonical = fs::canonicalize(&path).map_err(|_| {
            error(
                ErrorCode::DependencyMissing,
                "The declared executable was not found.",
            )
        })?;
        if path != canonical {
            return Err(error(
                ErrorCode::PathInvalid,
                "Use the canonical executable path, not a link.",
            ));
        }
        let mut file = ordinary_file(&canonical)?.take(BINARY_LIMIT + 1);
        let mut magic = [0; 4];
        file.read_exact(&mut magic)
            .map_err(|_| error(ErrorCode::PathInvalid, "Cannot inspect the executable."))?;
        if &magic != b"\x7fELF" {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "Only native Linux ELF executables are supported; scripts are not allowed.",
            ));
        }
        let mut hash = blake3::Hasher::new();
        hash.update(&magic);
        hash.update_reader(&mut file)
            .map_err(|_| error(ErrorCode::IoError, "Cannot fingerprint the executable."))?;
        if file.limit() == 0 {
            return Err(error(
                ErrorCode::OutputLimitExceeded,
                "The executable exceeds its byte limit.",
            ));
        }
        Ok(hash.finalize())
    })
    .await
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|_| error(ErrorCode::InternalError, "Local file worker failed."))?
}

fn process(executable: &Path, args: &[String]) -> ProcessRequest {
    let mut r = ProcessRequest::new(executable.to_owned(), Uuid::new_v4());
    r.args = args.iter().map(Into::into).collect();
    r.timeout = Duration::from_secs(5);
    r.stdout_limit = 256 * 1024;
    r.stderr_limit = 16 * 1024;
    r.cwd = Some(PathBuf::from("/"));
    r
}

fn process_error(err: crate::services::process_runner::ProcessRunnerError) -> ApiError {
    error(
        err.code,
        "The local tool process did not return a valid bounded result.",
    )
}

fn not_enabled() -> ApiError {
    error(
        ErrorCode::SecurityBlocked,
        "Review and enable this local tool before running it.",
    )
}
fn error(code: ErrorCode, message: impl Into<String>) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable: false,
        details: None,
    }
}
