//! Command execution orchestration over injected process/task boundaries.

use crate::adapters::command::{CommandSpec, PreparedCommand};
use crate::adapters::protocol::{
    error_code_for_exit_code, parse_jsonl, parse_result, ProtocolEvent,
};
use crate::error::{ApiError, ErrorCode};
use crate::services::process_runner::{EventSink, ProcessOutput, ProcessRequest, ProcessRunner};
use crate::services::task::{CreateTask, TaskRecord, TaskService, TaskServiceError};
use serde_json::Value;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct CommandExecutionResult {
    pub task: TaskRecord,
    pub data: Option<Value>,
    pub protocol_events: Vec<ProtocolEvent>,
    pub exit_code: Option<i32>,
}

pub struct CommandOrchestrator {
    runner: Arc<dyn ProcessRunner>,
    tasks: Arc<TaskService>,
}

impl CommandOrchestrator {
    pub fn new(runner: Arc<dyn ProcessRunner>, tasks: Arc<TaskService>) -> Self {
        Self { runner, tasks }
    }

    pub async fn execute(
        &self,
        spec: &CommandSpec,
        command: PreparedCommand,
        project_reference: Option<String>,
    ) -> Result<CommandExecutionResult, ApiError> {
        let task = self
            .tasks
            .create(CreateTask {
                operation_type: format!("{}.{}", spec.tool, spec.operation),
                project_reference,
                risk_level: spec.risk_level,
                operation_class: spec.operation_class(),
                actor: "local-user".to_owned(),
                local_session_id: "local-session".to_owned(),
                executable: command.executable.clone(),
                args: command.args.clone(),
                parent_task_id: None,
                retry_of_task_id: None,
            })
            .map_err(task_error)?;
        self.tasks.start(&task.id).map_err(task_error)?;

        let request_id = command.request_id;
        let cancellation = self
            .tasks
            .cancellation_token(&task.id)
            .map_err(task_error)?;
        let mut request = ProcessRequest::new(command.executable, request_id);
        request.args = command.args;
        request.cwd = command.cwd;
        request.timeout = command.timeout;
        request.stdout_limit = command.output_limit;
        request.stderr_limit = command.output_limit.min(1024 * 1024);
        request.stream_mode = command.stream_mode;
        request.cancellation = (*cancellation).clone();

        let task_service = self.tasks.clone();
        let task_id = task.id.clone();
        let sink: EventSink = Arc::new(move |event| {
            let value = &event.payload;
            match value.get("type").and_then(Value::as_str) {
                Some("progress") => {
                    let percent = value
                        .get("percent")
                        .and_then(Value::as_u64)
                        .map(|value| value.min(100) as u8);
                    if let Some(percent) = percent {
                        let _ = task_service.update_progress(
                            &task_id,
                            crate::services::task::TaskProgress::Percent(percent),
                            value.get("message").and_then(Value::as_str),
                        );
                    }
                }
                Some("warning") => {
                    let _ = task_service.publish_warning(
                        &task_id,
                        value
                            .get("code")
                            .and_then(Value::as_str)
                            .unwrap_or("TOOL_WARNING"),
                        value
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("Tool warning"),
                    );
                }
                Some("log") => {
                    if let Some(message) = value.get("message").and_then(Value::as_str) {
                        let _ = task_service.publish_log(&task_id, message);
                    }
                }
                _ => {}
            }
        });

        match self.runner.run(request, Some(sink)).await {
            Ok(output) => self.finish(spec, &task.id, output),
            Err(error) => {
                let _ = match error.code {
                    ErrorCode::ProcessCancelled => self.tasks.cancel(&task.id),
                    code => self.tasks.fail(&task.id, code, Some(&error.message)),
                };
                Err(ApiError {
                    code: error.code,
                    message: error.message,
                    retryable: matches!(
                        error.code,
                        ErrorCode::NetworkError | ErrorCode::ProcessTimeout
                    ),
                    details: None,
                })
            }
        }
    }

    fn finish(
        &self,
        spec: &CommandSpec,
        task_id: &str,
        output: ProcessOutput,
    ) -> Result<CommandExecutionResult, ApiError> {
        if output.exit_code != Some(0) {
            let code = classify_exit(output.exit_code, &output.stdout);
            let message = "The tool reported an unsuccessful operation.";
            let _ = self.tasks.fail(task_id, code, Some(message));
            return Err(api_error(code, message));
        }

        let (data, protocol_events) = if spec.supports_json_lines {
            let events = parse_jsonl(&output.stdout)?;
            let terminal = events.last().expect("validated stream has terminal event");
            match terminal.event_type.as_str() {
                "completed" => (terminal.payload.get("result").cloned(), events),
                "cancelled" => {
                    let _ = self.tasks.cancel(task_id);
                    return Err(api_error(
                        ErrorCode::ProcessCancelled,
                        "The tool cancelled the operation.",
                    ));
                }
                "failed" => {
                    let code = terminal
                        .payload
                        .get("error")
                        .and_then(Value::as_object)
                        .and_then(|error| error.get("code"))
                        .and_then(Value::as_str)
                        .map(map_protocol_code)
                        .unwrap_or(ErrorCode::InternalError);
                    let _ = self.tasks.fail(
                        task_id,
                        code,
                        Some("The tool reported a business failure."),
                    );
                    return Err(api_error(code, "The tool reported a business failure."));
                }
                _ => unreachable!("validated terminal event"),
            }
        } else if spec.supports_json {
            let result = parse_result(&output.stdout)?;
            if result.request_id != output.request_id.to_string() {
                let _ = self.tasks.fail(
                    task_id,
                    ErrorCode::ProtocolMismatch,
                    Some("requestId mismatch"),
                );
                return Err(api_error(
                    ErrorCode::ProtocolMismatch,
                    "Tool requestId did not match.",
                ));
            }
            if !result.ok {
                let error = result.error.expect("validated failed result");
                let code = map_protocol_code(&error.code);
                let _ = self.tasks.fail(task_id, code, Some(&error.message));
                return Err(ApiError {
                    code,
                    message: error.message,
                    retryable: error.retryable,
                    details: Some(error.details),
                });
            }
            (result.data, Vec::new())
        } else {
            (None, Vec::new())
        };

        let task = self
            .tasks
            .succeed(task_id, Some("Command completed"))
            .map_err(task_error)?;
        Ok(CommandExecutionResult {
            task,
            data,
            protocol_events,
            exit_code: output.exit_code,
        })
    }
}

fn classify_exit(exit_code: Option<i32>, stdout: &[u8]) -> ErrorCode {
    if let Ok(result) = parse_result(stdout) {
        if let Some(error) = result.error {
            return map_protocol_code(&error.code);
        }
    }
    exit_code
        .and_then(error_code_for_exit_code)
        .map(map_protocol_code)
        .unwrap_or(ErrorCode::InternalError)
}

fn map_protocol_code(code: &str) -> ErrorCode {
    match code {
        "INVALID_ARGUMENT" => ErrorCode::InvalidArgument,
        "DEPENDENCY_MISSING" => ErrorCode::DependencyMissing,
        "AUTH_REQUIRED" => ErrorCode::AuthRequired,
        "CONFLICT" => ErrorCode::Conflict,
        "SECURITY_BLOCKED" => ErrorCode::SecurityBlocked,
        "PROCESS_CANCELLED" => ErrorCode::ProcessCancelled,
        "NETWORK_ERROR" => ErrorCode::NetworkError,
        "PROTOCOL_MISMATCH" => ErrorCode::ProtocolMismatch,
        "MALFORMED_OUTPUT" => ErrorCode::MalformedOutput,
        "OUTPUT_LIMIT_EXCEEDED" => ErrorCode::OutputLimitExceeded,
        _ => ErrorCode::InternalError,
    }
}

fn task_error(error: TaskServiceError) -> ApiError {
    error.to_api_error()
}

fn api_error(code: ErrorCode, message: impl Into<String>) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable: false,
        details: None,
    }
}
