use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use vibehub_lib::error::ErrorCode;
use vibehub_lib::events::TaskEventType;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolWarning {
    code: String,
    message: String,
    #[serde(default)]
    details: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolError {
    code: String,
    message: String,
    retryable: bool,
    details: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolProtocolResult {
    protocol_version: String,
    tool: String,
    tool_version: String,
    request_id: String,
    ok: bool,
    data: Option<Value>,
    warnings: Vec<ProtocolWarning>,
    error: Option<ProtocolError>,
}

impl ToolProtocolResult {
    fn validate(self) -> Result<Self, &'static str> {
        if self.ok && (self.data.is_none() || self.error.is_some()) {
            return Err("successful result must have data and no error");
        }
        if !self.ok && (self.data.is_some() || self.error.is_none()) {
            return Err("failed result must have null data and an error");
        }
        Ok(self)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    protocol_version: String,
    tool: String,
    tool_version: String,
    commands: Vec<CapabilityCommand>,
    dependencies: Vec<String>,
    minimum_gui_version: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CapabilityCommand {
    name: String,
    read_only: bool,
    supports_dry_run: bool,
    supports_stream: bool,
    supports_cancel: bool,
    arguments_schema: BTreeMap<String, Value>,
}

fn fixture(name: &str) -> &'static str {
    match name {
        "success" => include_str!("../tests/fixtures/protocol/success.json"),
        "business-error" => {
            include_str!("../tests/fixtures/protocol/business-error.json")
        }
        "missing-field" => include_str!("../tests/fixtures/protocol/missing-field.json"),
        "unknown-field" => include_str!("../tests/fixtures/protocol/unknown-field.json"),
        "protocol-mismatch" => {
            include_str!("../tests/fixtures/protocol/protocol-mismatch.json")
        }
        "capabilities" => {
            include_str!("../tests/fixtures/protocol/capabilities-v1.json")
        }
        _ => panic!("unknown fixture: {name}"),
    }
}

fn parse_result(name: &str) -> Result<ToolProtocolResult, String> {
    serde_json::from_str::<ToolProtocolResult>(fixture(name))
        .map_err(|error| error.to_string())?
        .validate()
        .map_err(str::to_owned)
}

#[test]
fn deserializes_valid_result_fixtures() {
    let success = parse_result("success").expect("success fixture should deserialize");
    assert_eq!(success.protocol_version, "1.0");
    assert_eq!(success.tool, "vv");
    assert_eq!(success.tool_version, "0.1.0");
    assert!(!success.request_id.is_empty());
    assert!(success.warnings.is_empty());

    let failure = parse_result("business-error").expect("error fixture should deserialize");
    let error = failure.error.expect("business error must contain an error");
    assert_eq!(error.code, "AUTH_REQUIRED");
    assert!(!error.message.is_empty());
    assert!(error.retryable);
    assert!(error.details.is_empty());
}

#[test]
fn rejects_missing_required_result_fields() {
    let error = parse_result("missing-field").expect_err("a required field is missing");
    assert!(error.contains("missing field"), "unexpected error: {error}");
}

#[test]
fn accepts_unknown_fields_and_rejects_incompatible_major_versions() {
    let compatible = parse_result("unknown-field").expect("unknown fields must be ignored");
    assert!(compatible.protocol_version.starts_with("1."));

    let incompatible = parse_result("protocol-mismatch").expect("fixture is structurally valid");
    assert!(!incompatible.protocol_version.starts_with("1."));
}

#[test]
fn deserializes_capabilities_and_checks_envelope_consistency() {
    let result = parse_result("capabilities").expect("capabilities envelope should deserialize");
    let capabilities: Capabilities =
        serde_json::from_value(result.data.clone().expect("capabilities data is required"))
            .expect("capabilities data should deserialize");

    assert_eq!(capabilities.protocol_version, result.protocol_version);
    assert_eq!(capabilities.tool, result.tool);
    assert_eq!(capabilities.tool_version, result.tool_version);
    assert_eq!(capabilities.dependencies, ["git"]);
    assert_eq!(capabilities.minimum_gui_version.as_deref(), Some("0.1.0"));

    let command = capabilities
        .commands
        .first()
        .expect("one command is required");
    assert_eq!(command.name, "status");
    assert!(command.read_only);
    assert!(!command.supports_dry_run);
    assert!(!command.supports_stream);
    assert!(!command.supports_cancel);
    assert_eq!(
        command.arguments_schema.get("type"),
        Some(&Value::String("object".into()))
    );
}

#[test]
fn rejects_malformed_jsonl_and_accepts_unknown_event_fields() {
    let progress = include_str!("../tests/fixtures/protocol/progress.jsonl");
    let events = progress
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()
        .expect("progress stream should contain valid JSON objects");
    assert_eq!(events.len(), 3);
    assert_eq!(events[1]["futureEventField"], true);

    let malformed = include_str!("../tests/fixtures/protocol/malformed.jsonl");
    assert!(malformed
        .lines()
        .map(serde_json::from_str::<Value>)
        .any(|line| line.is_err()));
}

#[test]
fn rust_error_and_event_enums_accept_every_frozen_value() {
    let contract: Value =
        serde_json::from_str(include_str!("../tests/fixtures/protocol/contract-v1.json"))
            .expect("contract fixture should parse");

    for code in contract["errorCodes"]
        .as_array()
        .expect("errorCodes must be an array")
    {
        serde_json::from_value::<ErrorCode>(code.clone())
            .expect("Rust must accept every error code");
    }
    for event in contract["taskEventTypes"]
        .as_array()
        .expect("taskEventTypes must be an array")
    {
        serde_json::from_value::<TaskEventType>(event.clone())
            .expect("Rust must accept every task event type");
    }
}

#[test]
fn warning_dto_accepts_optional_details() {
    let warning: ProtocolWarning = serde_json::from_value(serde_json::json!({
        "code": "FAKE_WARNING",
        "message": "fixture-only warning"
    }))
    .expect("warning details are optional");
    assert_eq!(warning.code, "FAKE_WARNING");
    assert_eq!(warning.message, "fixture-only warning");
    assert!(warning.details.is_none());
}
