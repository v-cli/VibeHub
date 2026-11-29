use crate::error::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const PROTOCOL_MAJOR: u64 = 1;
pub const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_JSONL_LINE_BYTES: usize = 1024 * 1024;
pub const MAX_JSONL_BYTES: usize = 16 * 1024 * 1024;

/// A warning emitted by a Protocol result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProtocolWarning {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: BTreeMap<String, Value>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

/// An error emitted by a Protocol result. Codes remain strings so future tool codes are preserved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProtocolError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub details: BTreeMap<String, Value>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

/// A single Protocol v1 result envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolResult {
    pub protocol_version: String,
    pub tool: String,
    pub tool_version: String,
    pub request_id: String,
    pub ok: bool,
    pub data: Option<Value>,
    pub warnings: Vec<ProtocolWarning>,
    pub error: Option<ProtocolError>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

/// A command advertised by `capabilities --json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandCapability {
    pub name: String,
    pub read_only: bool,
    pub supports_dry_run: bool,
    pub supports_stream: bool,
    pub supports_cancel: bool,
    pub arguments_schema: Value,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

/// Protocol v1 capability payload. Unknown fields are retained for forward compatibility.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCapabilities {
    pub protocol_version: String,
    pub tool: String,
    pub tool_version: String,
    pub commands: Vec<CommandCapability>,
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub minimum_gui_version: Option<String>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

/// A validated JSONL event. Event-specific fields remain in `payload`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProtocolEvent {
    pub event_type: String,
    pub request_id: String,
    pub sequence: u64,
    pub payload: BTreeMap<String, Value>,
}

pub fn protocol_major(version: &str) -> Option<u64> {
    let (major, minor) = version.split_once('.')?;
    if minor.is_empty() || !minor.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    major.parse().ok()
}

pub fn validate_protocol_version(version: &str) -> Result<(), ApiError> {
    match protocol_major(version) {
        Some(PROTOCOL_MAJOR) => Ok(()),
        Some(found) => {
            let mut details = BTreeMap::new();
            details.insert(
                "foundProtocolVersion".to_owned(),
                Value::String(version.to_owned()),
            );
            details.insert(
                "supportedProtocolMajor".to_owned(),
                Value::Number(PROTOCOL_MAJOR.into()),
            );
            Err(ApiError {
                code: ErrorCode::ProtocolMismatch,
                message: format!("Unsupported protocol major version {found}."),
                retryable: false,
                details: Some(details),
            })
        }
        None => Err(api_error(
            ErrorCode::MalformedOutput,
            "The protocol version is not in MAJOR.MINOR form.",
        )),
    }
}

/// Returns the default stable protocol error code implied by an exit code.
/// Exit 1 and tool-specific exits require the structured error object.
pub fn error_code_for_exit_code(exit_code: i32) -> Option<&'static str> {
    match exit_code {
        0 | 1 => None,
        2 => Some("INVALID_ARGUMENT"),
        3 => Some("DEPENDENCY_MISSING"),
        4 => Some("AUTH_REQUIRED"),
        5 => Some("CONFLICT"),
        6 => Some("SECURITY_BLOCKED"),
        7 => Some("PROCESS_CANCELLED"),
        8 => Some("NETWORK_ERROR"),
        9 => Some("UNSUPPORTED_OPERATION"),
        _ => None,
    }
}

/// Parses one strict Protocol v1 result. Decoration or a second JSON value is rejected.
pub fn parse_result(bytes: &[u8]) -> Result<ProtocolResult, ApiError> {
    if bytes.len() > MAX_JSON_BYTES {
        return Err(api_error(
            ErrorCode::OutputLimitExceeded,
            "The structured result exceeded the output limit.",
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| {
        api_error(
            ErrorCode::MalformedOutput,
            "The structured result was not valid UTF-8.",
        )
    })?;
    let raw: Value = serde_json::from_str(text).map_err(|_| {
        api_error(
            ErrorCode::MalformedOutput,
            "The tool did not emit exactly one valid Protocol result.",
        )
    })?;
    validate_required_result_fields(&raw)?;
    let result: ProtocolResult = serde_json::from_value(raw).map_err(|_| {
        api_error(
            ErrorCode::MalformedOutput,
            "The tool result contains a field with an invalid type.",
        )
    })?;
    validate_result(&result)?;
    Ok(result)
}

pub fn parse_capabilities(bytes: &[u8]) -> Result<ToolCapabilities, ApiError> {
    let result = parse_result(bytes)?;
    let data = result.data.clone().ok_or_else(|| {
        api_error(
            ErrorCode::MalformedOutput,
            "A successful capabilities result must contain data.",
        )
    })?;
    let capabilities: ToolCapabilities = serde_json::from_value(data).map_err(|_| {
        api_error(
            ErrorCode::MalformedOutput,
            "The capabilities payload is missing a required field.",
        )
    })?;
    validate_protocol_version(&capabilities.protocol_version)?;
    if capabilities.tool != result.tool
        || capabilities.tool_version != result.tool_version
        || capabilities.protocol_version != result.protocol_version
    {
        return Err(api_error(
            ErrorCode::MalformedOutput,
            "The capabilities payload does not match its result envelope.",
        ));
    }
    if capabilities
        .commands
        .iter()
        .any(|command| command.name.is_empty())
    {
        return Err(api_error(
            ErrorCode::MalformedOutput,
            "A capability command name cannot be empty.",
        ));
    }
    Ok(capabilities)
}

pub fn parse_jsonl(bytes: &[u8]) -> Result<Vec<ProtocolEvent>, ApiError> {
    if bytes.len() > MAX_JSONL_BYTES {
        return Err(api_error(
            ErrorCode::OutputLimitExceeded,
            "The event stream exceeded the output limit.",
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| {
        api_error(
            ErrorCode::MalformedOutput,
            "The event stream was not valid UTF-8.",
        )
    })?;
    let mut events = Vec::new();
    let mut terminal_seen = false;
    let mut stream_request_id: Option<String> = None;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if line.len() > MAX_JSONL_LINE_BYTES || terminal_seen {
            return Err(api_error(
                if line.len() > MAX_JSONL_LINE_BYTES {
                    ErrorCode::OutputLimitExceeded
                } else {
                    ErrorCode::MalformedOutput
                },
                "The event stream is invalid.",
            ));
        }
        let mut object: BTreeMap<String, Value> = serde_json::from_str(line).map_err(|_| {
            api_error(
                ErrorCode::MalformedOutput,
                "An event stream line is not a valid JSON object.",
            )
        })?;
        let event_type = take_string(&mut object, "type")?;
        let request_id = take_string(&mut object, "requestId")?;
        if stream_request_id
            .as_ref()
            .is_some_and(|expected| expected != &request_id)
        {
            return Err(api_error(
                ErrorCode::MalformedOutput,
                "All events in a stream must use the same requestId.",
            ));
        }
        stream_request_id.get_or_insert_with(|| request_id.clone());
        let sequence = object
            .remove("sequence")
            .and_then(|value| value.as_u64())
            .ok_or_else(|| missing_event_field("sequence"))?;
        if sequence != events.len() as u64 {
            return Err(api_error(
                ErrorCode::MalformedOutput,
                "Event sequence numbers must start at zero and increase by one.",
            ));
        }
        validate_event_payload(&event_type, &object)?;
        terminal_seen = matches!(event_type.as_str(), "completed" | "failed" | "cancelled");
        events.push(ProtocolEvent {
            event_type,
            request_id,
            sequence,
            payload: object,
        });
    }
    if events.is_empty() || !terminal_seen {
        return Err(api_error(
            ErrorCode::MalformedOutput,
            "The event stream has no terminal event.",
        ));
    }
    Ok(events)
}

fn validate_required_result_fields(raw: &Value) -> Result<(), ApiError> {
    let object = raw.as_object().ok_or_else(|| {
        api_error(
            ErrorCode::MalformedOutput,
            "The Protocol result must be a JSON object.",
        )
    })?;
    for field in [
        "protocolVersion",
        "tool",
        "toolVersion",
        "requestId",
        "ok",
        "data",
        "warnings",
        "error",
    ] {
        if !object.contains_key(field) {
            return Err(api_error(
                ErrorCode::MalformedOutput,
                format!("The Protocol result is missing required field {field}."),
            ));
        }
    }
    if let Some(error) = object.get("error").and_then(Value::as_object) {
        for field in ["code", "message", "retryable", "details"] {
            if !error.contains_key(field) {
                return Err(api_error(
                    ErrorCode::MalformedOutput,
                    format!("The error object is missing required field {field}."),
                ));
            }
        }
        if !error.get("details").is_some_and(Value::is_object) {
            return Err(api_error(
                ErrorCode::MalformedOutput,
                "The error details field must be an object.",
            ));
        }
    }
    Ok(())
}

fn validate_result(result: &ProtocolResult) -> Result<(), ApiError> {
    validate_protocol_version(&result.protocol_version)?;
    let valid = if result.ok {
        result.data.is_some() && result.error.is_none()
    } else {
        result.data.is_none() && result.error.is_some()
    };
    if !valid {
        return Err(api_error(
            ErrorCode::MalformedOutput,
            "The ok, data, and error fields are inconsistent.",
        ));
    }
    Ok(())
}

fn validate_event_payload(
    event_type: &str,
    payload: &BTreeMap<String, Value>,
) -> Result<(), ApiError> {
    let string = |field: &str| {
        payload
            .get(field)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| missing_event_field(field))
    };
    match event_type {
        "started" => {
            string("operation")?;
        }
        "progress" => {
            payload
                .get("current")
                .and_then(Value::as_u64)
                .ok_or_else(|| missing_event_field("current"))?;
            string("message")?;
        }
        "warning" => {
            string("code")?;
            string("message")?;
            if !payload.get("details").is_some_and(Value::is_object) {
                return Err(missing_event_field("details"));
            }
        }
        "log" => {
            string("level")?;
            string("message")?;
        }
        "waiting_confirmation" => {
            string("promptCode")?;
            string("message")?;
        }
        "completed" => {
            if payload.get("ok") != Some(&Value::Bool(true)) || !payload.contains_key("result") {
                return Err(missing_event_field("ok/result"));
            }
        }
        "failed" => {
            if payload.get("ok") != Some(&Value::Bool(false)) {
                return Err(missing_event_field("ok"));
            }
            let error = payload
                .get("error")
                .and_then(Value::as_object)
                .ok_or_else(|| missing_event_field("error"))?;
            if ["code", "message", "retryable", "details"]
                .iter()
                .any(|field| !error.contains_key(*field))
                || !error.get("details").is_some_and(Value::is_object)
            {
                return Err(missing_event_field("error fields"));
            }
        }
        "cancelled" => {
            string("message")?;
        }
        _ => {}
    }
    Ok(())
}

fn take_string(object: &mut BTreeMap<String, Value>, field: &str) -> Result<String, ApiError> {
    object
        .remove(field)
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| missing_event_field(field))
}

fn missing_event_field(field: &str) -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        format!("An event is missing required field {field}."),
    )
}

pub(crate) fn api_error(code: ErrorCode, message: impl Into<String>) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable: false,
        details: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_success_and_business_error_fixtures() {
        let success = include_bytes!("../../tests/fixtures/protocol/success.json");
        assert!(parse_result(success).unwrap().ok);
        let failure = include_bytes!("../../tests/fixtures/protocol/business-error.json");
        let parsed = parse_result(failure).unwrap();
        assert!(!parsed.ok);
        assert_eq!(parsed.error.unwrap().code, "AUTH_REQUIRED");
    }

    #[test]
    fn accepts_unknown_result_and_capability_fields() {
        let bytes = include_bytes!("../../tests/fixtures/protocol/unknown-field.json");
        let capabilities = parse_capabilities(bytes).expect("unknown fields must be accepted");
        assert!(capabilities.extensions.contains_key("futureField"));
    }

    #[test]
    fn rejects_missing_fields_and_decoration() {
        let missing = include_bytes!("../../tests/fixtures/protocol/missing-field.json");
        assert_eq!(
            parse_result(missing).unwrap_err().code,
            ErrorCode::MalformedOutput
        );
        let decorated = b"Vibe Tool\n{\"protocolVersion\":\"1.0\"}";
        assert_eq!(
            parse_result(decorated).unwrap_err().code,
            ErrorCode::MalformedOutput
        );
    }

    #[test]
    fn maps_standard_exit_codes_without_parsing_messages() {
        assert_eq!(error_code_for_exit_code(4), Some("AUTH_REQUIRED"));
        assert_eq!(error_code_for_exit_code(8), Some("NETWORK_ERROR"));
        assert_eq!(error_code_for_exit_code(12), None);
    }

    #[test]
    fn rejects_incompatible_major() {
        let bytes = include_bytes!("../../tests/fixtures/protocol/protocol-mismatch.json");
        assert_eq!(
            parse_result(bytes).unwrap_err().code,
            ErrorCode::ProtocolMismatch
        );
    }

    #[test]
    fn parses_valid_jsonl_and_rejects_malformed_stream() {
        let progress = include_bytes!("../../tests/fixtures/protocol/progress.jsonl");
        assert_eq!(parse_jsonl(progress).unwrap().len(), 3);
        let warning = include_bytes!("../../tests/fixtures/protocol/warning-and-completed.jsonl");
        assert_eq!(parse_jsonl(warning).unwrap().len(), 3);
        let malformed = include_bytes!("../../tests/fixtures/protocol/malformed.jsonl");
        assert_eq!(
            parse_jsonl(malformed).unwrap_err().code,
            ErrorCode::MalformedOutput
        );
    }
}
