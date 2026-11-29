use std::{ffi::OsString, path::PathBuf, sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::sync::mpsc;
use uuid::Uuid;
use vibehub_lib::{
    error::ErrorCode,
    services::process_runner::{
        EventSink, ProcessEventKind, ProcessRequest, ProcessRunner, StreamMode, TokioProcessRunner,
    },
};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_process_fixture"))
        .canonicalize()
        .expect("fixture path")
}

fn request(mode: &str, stream_mode: StreamMode) -> ProcessRequest {
    let mut request = ProcessRequest::new(fixture(), Uuid::new_v4());
    request.args.push(OsString::from(mode));
    request.stream_mode = stream_mode;
    request.timeout = Duration::from_secs(5);
    request
}

#[tokio::test]
async fn executes_json_and_keeps_shell_metacharacters_literal() {
    let runner = TokioProcessRunner::default();
    let temp = TempDir::new().unwrap();
    let marker = temp.path().join("must not exist");
    let hostile = format!(";&|$()<> & echo injected > {}", marker.display());
    let mut request = request("echo-args", StreamMode::Json);
    request.args.push(OsString::from("path with spaces"));
    request.args.push(OsString::from(&hostile));

    let output = runner.run(request, None).await.unwrap();
    assert_eq!(
        output.json,
        Some(serde_json::json!(["path with spaces", hostile]))
    );
    assert!(
        !marker.exists(),
        "argument was unexpectedly shell interpreted"
    );
}

#[tokio::test]
async fn jsonl_events_are_delivered_before_process_completion() {
    let runner = Arc::new(TokioProcessRunner::default());
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let sink: EventSink = Arc::new(move |event| {
        sender.send(event).unwrap();
    });
    let background = {
        let runner = runner.clone();
        tokio::spawn(async move {
            runner
                .run(request("jsonl", StreamMode::JsonLines), Some(sink))
                .await
        })
    };

    let first = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.kind, ProcessEventKind::Started);
    assert!(
        !background.is_finished(),
        "event delivery was not streaming"
    );

    let output = background.await.unwrap().unwrap();
    assert_eq!(output.events.len(), 3);
    assert!(output
        .events
        .iter()
        .any(|event| event.kind == ProcessEventKind::Completed));
}

#[tokio::test]
async fn malformed_json_and_jsonl_map_to_stable_error() {
    let runner = TokioProcessRunner::default();
    for mode in [StreamMode::Json, StreamMode::JsonLines] {
        let error = runner
            .run(request("malformed", mode), None)
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::MalformedOutput);
    }
}

#[tokio::test]
async fn unknown_and_incomplete_jsonl_protocols_produce_warnings() {
    let runner = TokioProcessRunner::default();
    let output = runner
        .run(request("jsonl-unknown", StreamMode::JsonLines), None)
        .await
        .unwrap();
    assert_eq!(output.events[0].kind, ProcessEventKind::Warning);
    assert_eq!(
        output.events[0].original_type.as_deref(),
        Some("future_event")
    );

    let output = runner
        .run(request("jsonl-no-completed", StreamMode::JsonLines), None)
        .await
        .unwrap();
    assert!(output
        .warnings
        .iter()
        .any(|warning| warning.code == "PROTOCOL_COMPLETED_EVENT_MISSING"));
}

#[tokio::test]
async fn stdout_and_stderr_have_independent_bounded_capture() {
    let runner = TokioProcessRunner::default();
    let mut stdout_request = request("huge", StreamMode::RawText);
    stdout_request.stdout_limit = 16 * 1024;

    let error = runner.run(stdout_request, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::OutputLimitExceeded);
    let output = error.output.unwrap();
    assert!(output.truncated);
    assert_eq!(output.stdout.len(), 16 * 1024);
    assert!(output.stderr.is_empty());

    let mut stderr_request = request("huge-stderr", StreamMode::RawText);
    stderr_request.stderr_limit = 12 * 1024;
    let error = runner.run(stderr_request, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::OutputLimitExceeded);
    let output = error.output.unwrap();
    assert_eq!(output.stderr.len(), 12 * 1024);
    assert!(output.stdout.is_empty());
}

#[tokio::test]
async fn timeout_terminates_the_spawned_process_tree() {
    let runner = TokioProcessRunner::default();
    let temp = TempDir::new().unwrap();
    let marker = temp.path().join("child-marker");
    let mut request = request("spawn-child", StreamMode::RawText);
    request.args.push(marker.clone().into_os_string());
    request.timeout = Duration::from_millis(200);

    let error = runner.run(request, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::ProcessTimeout);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(
        !marker.exists(),
        "a child process survived tree termination"
    );
}

#[tokio::test]
async fn cancellation_terminates_the_active_process_tree() {
    let runner = Arc::new(TokioProcessRunner::default());
    let temp = TempDir::new().unwrap();
    let marker = temp.path().join("cancelled-child-marker");
    let mut request = request("spawn-child", StreamMode::RawText);
    request.args.push(marker.clone().into_os_string());
    let request_id = request.request_id;
    let task = {
        let runner = runner.clone();
        tokio::spawn(async move { runner.run(request, None).await })
    };

    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(runner.cancel(request_id));
    let error = task.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::ProcessCancelled);
    assert!(error.output.unwrap().cancelled);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(!marker.exists(), "a child process survived cancellation");
}

#[tokio::test]
async fn secret_environment_keys_are_not_inherited_or_forwarded() {
    let runner = TokioProcessRunner::default();
    let mut secret_request = request("print-env", StreamMode::RawText);
    secret_request
        .args
        .push(OsString::from("VIBEGUI_TEST_TOKEN"));
    secret_request.env_allowlist.insert(
        OsString::from("VIBEGUI_TEST_TOKEN"),
        OsString::from("super-secret-value"),
    );

    let output = runner.run(secret_request, None).await.unwrap();
    assert_eq!(output.stdout, b"false\n");

    let mut safe_request = request("print-env", StreamMode::RawText);
    safe_request
        .args
        .push(OsString::from("GIT_TERMINAL_PROMPT"));
    safe_request
        .env_allowlist
        .insert(OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0"));
    let output = runner.run(safe_request, None).await.unwrap();
    assert_eq!(output.stdout, b"true\n");

    let mut unregistered_request = request("print-env", StreamMode::RawText);
    unregistered_request
        .args
        .push(OsString::from("VIBEGUI_UNREGISTERED_FLAG"));
    unregistered_request.env_allowlist.insert(
        OsString::from("VIBEGUI_UNREGISTERED_FLAG"),
        OsString::from("must-not-pass"),
    );
    let output = runner.run(unregistered_request, None).await.unwrap();
    assert_eq!(output.stdout, b"false\n");
}

#[tokio::test]
async fn raw_mode_preserves_non_utf8_output_and_stderr_is_separate() {
    let runner = TokioProcessRunner::default();
    let binary = runner
        .run(request("non-utf8", StreamMode::RawText), None)
        .await
        .unwrap();
    assert_eq!(binary.stdout, vec![0xff, 0xfe, 0xfd]);

    let stderr = runner
        .run(request("stderr", StreamMode::RawText), None)
        .await
        .unwrap();
    assert!(stderr.stdout.is_empty());
    assert_eq!(stderr.stderr, b"fixture error\n");
}

#[tokio::test]
async fn relative_and_missing_executables_are_rejected_before_spawn() {
    let runner = TokioProcessRunner::default();
    let relative = ProcessRequest::new(PathBuf::from("process_fixture"), Uuid::new_v4());
    let error = runner.run(relative, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::IoError);
    assert!(error.output.is_none());

    let temp = TempDir::new().unwrap();
    let missing = ProcessRequest::new(temp.path().join("missing-tool.exe"), Uuid::new_v4());
    let error = runner.run(missing, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::DependencyMissing);
    assert!(error.output.is_none());
}
