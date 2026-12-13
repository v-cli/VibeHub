//! The only supported entry point for launching external CLI processes.

use crate::{
    error::{ApiWarning, ErrorCode},
    security::process::{
        canonical_cwd, canonical_executable, configure_process_group, sanitized_environment,
        ProcessTree,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    future::Future,
    path::PathBuf,
    pin::Pin,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{mpsc, Notify},
};
use uuid::Uuid;

const PROCESS_TREE_WARNING: &str = "PROCESS_TREE_TERMINATION_UNCERTAIN";
const PROTOCOL_WARNING: &str = "PROTOCOL_COMPLETED_EVENT_MISSING";

/// How stdout produced by a child process is interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamMode {
    Json,
    JsonLines,
    RawText,
}

/// A cloneable cooperative cancellation signal.
#[derive(Clone, Default)]
pub struct CancellationToken {
    inner: Arc<CancellationState>,
}

#[derive(Default)]
struct CancellationState {
    cancelled: AtomicBool,
    notify: Notify,
}

impl CancellationToken {
    pub fn cancel(&self) {
        if !self.inner.cancelled.swap(true, Ordering::SeqCst) {
            self.inner.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    async fn cancelled(&self) {
        loop {
            let notified = self.inner.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// Fully specified native process invocation. Arguments are always passed as
/// an OS argument array and are never interpreted by a shell.
#[derive(Clone)]
pub struct ProcessRequest {
    pub executable: PathBuf,
    pub args: Vec<OsString>,
    pub stdin_bytes: Option<Vec<u8>>,
    pub cwd: Option<PathBuf>,
    pub env_allowlist: BTreeMap<OsString, OsString>,
    pub request_id: Uuid,
    pub timeout: Duration,
    pub stdout_limit: usize,
    pub stderr_limit: usize,
    pub line_limit: usize,
    pub stream_mode: StreamMode,
    pub cancellation: CancellationToken,
}

impl ProcessRequest {
    /// Conservative defaults suitable for short machine-readable CLI calls.
    pub fn new(executable: PathBuf, request_id: Uuid) -> Self {
        Self {
            executable,
            args: Vec::new(),
            stdin_bytes: None,
            cwd: None,
            env_allowlist: BTreeMap::new(),
            request_id,
            timeout: Duration::from_secs(30),
            stdout_limit: 4 * 1024 * 1024,
            stderr_limit: 1024 * 1024,
            line_limit: 256 * 1024,
            stream_mode: StreamMode::Json,
            cancellation: CancellationToken::default(),
        }
    }
}

/// A normalized event emitted while consuming JSONL stdout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessEvent {
    pub kind: ProcessEventKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_type: Option<String>,
    pub payload: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessEventKind {
    Started,
    Progress,
    Warning,
    Completed,
}

/// Callback used for incremental JSONL delivery. Implementations must return
/// quickly; UI adapters should enqueue rather than block runtime I/O workers.
pub type EventSink = Arc<dyn Fn(ProcessEvent) + Send + Sync + 'static>;

/// Bounded output and execution metadata returned for a completed process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessOutput {
    pub request_id: Uuid,
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub json: Option<Value>,
    pub events: Vec<ProcessEvent>,
    pub started_at_ms: u64,
    pub finished_at_ms: u64,
    pub cancelled: bool,
    pub timed_out: bool,
    pub truncated: bool,
    pub warnings: Vec<ApiWarning>,
}

/// Stable process error with an optional bounded partial result.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessRunnerError {
    pub code: ErrorCode,
    pub message: String,
    pub output: Option<ProcessOutput>,
}

impl ProcessRunnerError {
    fn before_spawn(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            output: None,
        }
    }

    fn with_output(code: ErrorCode, message: impl Into<String>, output: ProcessOutput) -> Self {
        Self {
            code,
            message: message.into(),
            output: Some(output),
        }
    }
}

pub type ProcessFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ProcessOutput, ProcessRunnerError>> + Send + 'a>>;

/// Mockable, object-safe process execution boundary.
pub trait ProcessRunner: Send + Sync {
    fn run<'a>(
        &'a self,
        request: ProcessRequest,
        event_sink: Option<EventSink>,
    ) -> ProcessFuture<'a>;

    /// Cancels a currently registered request. Returns false when no matching
    /// process is active (or it has already completed).
    fn cancel(&self, request_id: Uuid) -> bool;
}

/// Tokio-backed native process runner.
#[derive(Default)]
pub struct TokioProcessRunner {
    active: Mutex<HashMap<Uuid, CancellationToken>>,
}

impl ProcessRunner for TokioProcessRunner {
    fn run<'a>(
        &'a self,
        request: ProcessRequest,
        event_sink: Option<EventSink>,
    ) -> ProcessFuture<'a> {
        Box::pin(async move { self.run_inner(request, event_sink).await })
    }

    fn cancel(&self, request_id: Uuid) -> bool {
        let token = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&request_id)
            .cloned();
        if let Some(token) = token {
            token.cancel();
            true
        } else {
            false
        }
    }
}

impl TokioProcessRunner {
    async fn run_inner(
        &self,
        request: ProcessRequest,
        event_sink: Option<EventSink>,
    ) -> Result<ProcessOutput, ProcessRunnerError> {
        validate_limits(&request)?;
        let executable = canonical_executable(&request.executable).map_err(|error| {
            let code = if error.kind() == std::io::ErrorKind::NotFound {
                ErrorCode::DependencyMissing
            } else {
                ErrorCode::IoError
            };
            ProcessRunnerError::before_spawn(code, "executable could not be resolved")
        })?;
        let cwd = canonical_cwd(request.cwd.as_deref()).map_err(|_| {
            ProcessRunnerError::before_spawn(
                ErrorCode::IoError,
                "working directory could not be resolved",
            )
        })?;

        if request.cancellation.is_cancelled() {
            return Err(ProcessRunnerError::before_spawn(
                ErrorCode::ProcessCancelled,
                "process request was cancelled before launch",
            ));
        }

        let registered = request.cancellation.clone();
        {
            let mut active = self
                .active
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if active.contains_key(&request.request_id) {
                return Err(ProcessRunnerError::before_spawn(
                    ErrorCode::InvalidArgument,
                    "request id is already active",
                ));
            }
            active.insert(request.request_id, registered.clone());
        }
        let _registration = ActiveRegistration {
            active: &self.active,
            request_id: request.request_id,
        };

        if request
            .stdin_bytes
            .as_ref()
            .is_some_and(|bytes| bytes.len() > 1024 * 1024)
        {
            return Err(ProcessRunnerError::before_spawn(
                ErrorCode::InvalidArgument,
                "stdin input exceeds its byte limit",
            ));
        }
        let started_at_ms = unix_time_ms();
        let mut command = Command::new(executable);
        command
            .args(&request.args)
            .stdin(if request.stdin_bytes.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .env_clear()
            .envs(sanitized_environment(&request.env_allowlist));
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        configure_process_group(&mut command);

        let mut child = command.spawn().map_err(|error| {
            let code = if error.kind() == std::io::ErrorKind::NotFound {
                ErrorCode::DependencyMissing
            } else {
                ErrorCode::IoError
            };
            ProcessRunnerError::before_spawn(code, "failed to start executable")
        })?;

        let mut warnings = Vec::new();
        let process_tree = match ProcessTree::attach(&child) {
            Ok(tree) => Some(tree),
            Err(_) => {
                warnings.push(warning(
                    PROCESS_TREE_WARNING,
                    "platform process-tree containment could not be established",
                ));
                None
            }
        };

        let stdin_task = match request.stdin_bytes {
            Some(bytes) => {
                let mut stdin = child.stdin.take().ok_or_else(|| {
                    ProcessRunnerError::before_spawn(
                        ErrorCode::IoError,
                        "stdin pipe was unavailable",
                    )
                })?;
                Some(tokio::spawn(async move {
                    stdin.write_all(&bytes).await?;
                    stdin.shutdown().await
                }))
            }
            None => None,
        };
        let stdout = child.stdout.take().ok_or_else(|| {
            ProcessRunnerError::before_spawn(ErrorCode::IoError, "stdout pipe was unavailable")
        })?;
        let stderr = child.stderr.take().ok_or_else(|| {
            ProcessRunnerError::before_spawn(ErrorCode::IoError, "stderr pipe was unavailable")
        })?;

        let (limit_tx, mut limit_rx) = mpsc::channel(2);
        let stdout_task = tokio::spawn(capture_stdout(
            stdout,
            request.stdout_limit,
            request.line_limit,
            request.stream_mode,
            event_sink,
            limit_tx.clone(),
        ));
        let stderr_task = tokio::spawn(capture_bytes(
            stderr,
            request.stderr_limit,
            OutputStream::Stderr,
            limit_tx,
        ));

        let deadline = tokio::time::sleep(request.timeout);
        tokio::pin!(deadline);
        let (status, cancelled, timed_out, limit_exceeded) = tokio::select! {
            status = child.wait() => (Some(status), false, false, None),
            _ = registered.cancelled() => (None, true, false, None),
            _ = &mut deadline => (None, false, true, None),
            Some(exceeded) = limit_rx.recv() => (None, false, false, Some(exceeded)),
        };

        let exited_naturally = status.is_some();
        let status = if let Some(status) = status {
            status.map_err(|_| {
                ProcessRunnerError::before_spawn(ErrorCode::IoError, "failed to wait for process")
            })?
        } else {
            if let Some(tree) = process_tree.as_ref() {
                if tree.kill().is_err() {
                    warnings.push(warning(
                        PROCESS_TREE_WARNING,
                        "process-tree termination could not be fully confirmed",
                    ));
                    let _ = child.start_kill();
                }
            } else {
                let _ = child.start_kill();
            }
            child.wait().await.map_err(|_| {
                ProcessRunnerError::before_spawn(
                    ErrorCode::IoError,
                    "failed to reap terminated process",
                )
            })?
        };

        // A CLI is not allowed to leave detached descendants behind. Closing
        // the process group/job after the leader exits also guarantees inherited
        // stdout/stderr handles cannot keep the bounded readers alive forever.
        if exited_naturally {
            if let Some(tree) = process_tree.as_ref() {
                if tree.kill().is_err() {
                    warnings.push(warning(
                        PROCESS_TREE_WARNING,
                        "descendant cleanup after process exit could not be fully confirmed",
                    ));
                }
            }
        }

        let stdout_capture = stdout_task.await.map_err(|_| {
            ProcessRunnerError::before_spawn(ErrorCode::IoError, "stdout reader failed")
        })??;
        let stderr_capture = stderr_task.await.map_err(|_| {
            ProcessRunnerError::before_spawn(ErrorCode::IoError, "stderr reader failed")
        })??;

        let mut output = ProcessOutput {
            request_id: request.request_id,
            exit_code: status.code(),
            stdout: stdout_capture.bytes,
            stderr: stderr_capture.bytes,
            json: None,
            events: stdout_capture.events,
            started_at_ms,
            finished_at_ms: unix_time_ms(),
            cancelled,
            timed_out,
            truncated: stdout_capture.truncated || stderr_capture.truncated,
            warnings,
        };

        if timed_out || cancelled || limit_exceeded.is_some() || output.truncated {
            if let Some(task) = &stdin_task {
                task.abort();
            }
        }
        if timed_out {
            return Err(ProcessRunnerError::with_output(
                ErrorCode::ProcessTimeout,
                "process exceeded its execution timeout",
                output,
            ));
        }
        if cancelled {
            return Err(ProcessRunnerError::with_output(
                ErrorCode::ProcessCancelled,
                "process was cancelled",
                output,
            ));
        }
        if limit_exceeded.is_some() || output.truncated {
            return Err(ProcessRunnerError::with_output(
                ErrorCode::OutputLimitExceeded,
                "process output exceeded its configured byte or line limit",
                output,
            ));
        }

        if let Some(mut task) = stdin_task {
            let input_ok = matches!(
                tokio::time::timeout(Duration::from_secs(1), &mut task).await,
                Ok(Ok(Ok(())))
            );
            task.abort();
            if status.success() && !input_ok {
                return Err(ProcessRunnerError::with_output(
                    ErrorCode::IoError,
                    "stdin input was not fully delivered",
                    output,
                ));
            }
        }
        match request.stream_mode {
            StreamMode::Json => match serde_json::from_slice(&output.stdout) {
                Ok(value) => output.json = Some(value),
                Err(_) => {
                    return Err(ProcessRunnerError::with_output(
                        ErrorCode::MalformedOutput,
                        "stdout was not valid JSON",
                        output,
                    ));
                }
            },
            StreamMode::JsonLines => {
                if stdout_capture.malformed {
                    return Err(ProcessRunnerError::with_output(
                        ErrorCode::MalformedOutput,
                        "stdout contained invalid JSONL",
                        output,
                    ));
                }
                if !output
                    .events
                    .iter()
                    .any(|event| event.kind == ProcessEventKind::Completed)
                {
                    output.warnings.push(warning(
                        PROTOCOL_WARNING,
                        "process exited without a completed event",
                    ));
                }
            }
            StreamMode::RawText => {}
        }

        Ok(output)
    }
}

struct ActiveRegistration<'a> {
    active: &'a Mutex<HashMap<Uuid, CancellationToken>>,
    request_id: Uuid,
}

impl Drop for ActiveRegistration<'_> {
    fn drop(&mut self) {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.request_id);
    }
}

#[allow(clippy::result_large_err)]
fn validate_limits(request: &ProcessRequest) -> Result<(), ProcessRunnerError> {
    if request.timeout.is_zero()
        || request.stdout_limit == 0
        || request.stderr_limit == 0
        || request.line_limit == 0
    {
        return Err(ProcessRunnerError::before_spawn(
            ErrorCode::InvalidArgument,
            "timeout and output limits must be greater than zero",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum OutputStream {
    Stdout,
    Stderr,
}

struct Capture {
    bytes: Vec<u8>,
    events: Vec<ProcessEvent>,
    malformed: bool,
    truncated: bool,
}

async fn capture_stdout<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
    line_limit: usize,
    mode: StreamMode,
    sink: Option<EventSink>,
    limit_tx: mpsc::Sender<OutputStream>,
) -> Result<Capture, ProcessRunnerError> {
    if mode != StreamMode::JsonLines {
        return capture_stream(reader, limit, OutputStream::Stdout, limit_tx).await;
    }

    let mut capture = Capture {
        bytes: Vec::with_capacity(limit.min(64 * 1024)),
        events: Vec::new(),
        malformed: false,
        truncated: false,
    };
    let mut pending_line = Vec::with_capacity(line_limit.min(8 * 1024));
    let mut buffer = [0_u8; 8192];

    loop {
        let read = reader.read(&mut buffer).await.map_err(|_| {
            ProcessRunnerError::before_spawn(ErrorCode::IoError, "failed to read process output")
        })?;
        if read == 0 {
            if !pending_line.is_empty() {
                consume_jsonl_line(&mut capture, &pending_line, sink.as_ref());
            }
            return Ok(capture);
        }

        let remaining = limit.saturating_sub(capture.bytes.len());
        let retained = remaining.min(read);
        capture.bytes.extend_from_slice(&buffer[..retained]);
        if retained < read {
            capture.truncated = true;
            let _ = limit_tx.send(OutputStream::Stdout).await;
            return Ok(capture);
        }

        for byte in &buffer[..read] {
            if *byte == b'\n' {
                consume_jsonl_line(&mut capture, &pending_line, sink.as_ref());
                pending_line.clear();
            } else {
                if pending_line.len() == line_limit {
                    capture.truncated = true;
                    let _ = limit_tx.send(OutputStream::Stdout).await;
                    return Ok(capture);
                }
                pending_line.push(*byte);
            }
        }
    }
}

fn consume_jsonl_line(capture: &mut Capture, line: &[u8], sink: Option<&EventSink>) {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.is_empty() {
        return;
    }
    match parse_event(line) {
        Some(event) => {
            if let Some(sink) = sink {
                sink(event.clone());
            }
            capture.events.push(event);
        }
        None => capture.malformed = true,
    }
}

async fn capture_bytes<R: AsyncRead + Unpin>(
    reader: R,
    limit: usize,
    stream: OutputStream,
    limit_tx: mpsc::Sender<OutputStream>,
) -> Result<Capture, ProcessRunnerError> {
    capture_stream(reader, limit, stream, limit_tx).await
}

async fn capture_stream<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
    stream: OutputStream,
    limit_tx: mpsc::Sender<OutputStream>,
) -> Result<Capture, ProcessRunnerError> {
    let mut bytes = Vec::with_capacity(limit.min(64 * 1024));
    let mut buffer = [0_u8; 8192];
    loop {
        let read = reader.read(&mut buffer).await.map_err(|_| {
            ProcessRunnerError::before_spawn(ErrorCode::IoError, "failed to read process output")
        })?;
        if read == 0 {
            return Ok(Capture {
                bytes,
                events: Vec::new(),
                malformed: false,
                truncated: false,
            });
        }
        let remaining = limit.saturating_sub(bytes.len());
        let retained = remaining.min(read);
        bytes.extend_from_slice(&buffer[..retained]);
        if retained < read {
            let _ = limit_tx.send(stream).await;
            return Ok(Capture {
                bytes,
                events: Vec::new(),
                malformed: false,
                truncated: true,
            });
        }
    }
}

fn parse_event(line: &[u8]) -> Option<ProcessEvent> {
    let payload: Value = serde_json::from_slice(line).ok()?;
    let event_type = payload
        .as_object()?
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_owned)?;
    let (kind, original_type) = match event_type.as_str() {
        "started" => (ProcessEventKind::Started, None),
        "progress" => (ProcessEventKind::Progress, None),
        "warning" => (ProcessEventKind::Warning, None),
        "completed" => (ProcessEventKind::Completed, None),
        _ => (ProcessEventKind::Warning, Some(event_type)),
    };
    Some(ProcessEvent {
        kind,
        original_type,
        payload,
    })
}

fn warning(code: &str, message: &str) -> ApiWarning {
    ApiWarning {
        code: code.to_owned(),
        message: message.to_owned(),
        details: None,
    }
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_jsonl_event_is_preserved_as_warning() {
        let event = parse_event(br#"{"type":"future_event","value":1}"#).unwrap();
        assert_eq!(event.kind, ProcessEventKind::Warning);
        assert_eq!(event.original_type.as_deref(), Some("future_event"));
    }

    #[test]
    fn malformed_jsonl_does_not_panic() {
        assert!(parse_event(b"not-json").is_none());
        assert!(parse_event(br#"{"value":1}"#).is_none());
    }
}
