//! Narrow ACF adapter. Never maps ACF's write operations to Hub commands.
use crate::{
    adapters::protocol::{CommandCapability, ToolCapabilities},
    error::{ApiError, ErrorCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

pub const READ_OPERATIONS: [&str; 2] = ["status", "context explain"];

pub fn error(code: ErrorCode, message: &str) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable: false,
        details: None,
    }
}

fn malformed() -> ApiError {
    error(
        ErrorCode::MalformedOutput,
        "ACF returned an invalid read-only response.",
    )
}

pub fn envelope(value: Value, exit: Option<i32>) -> Result<(String, Value), ApiError> {
    if value["tool"] != "acf" || value["protocolVersion"] != "acf/1.0" {
        return Err(error(
            ErrorCode::ProtocolMismatch,
            "This workflow requires ACF protocol acf/1.0.",
        ));
    }
    let version = value["toolVersion"]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 64)
        .ok_or_else(malformed)?;
    // ACF generates its own request UUID; it has no --request-id input.
    if value["requestId"]
        .as_str()
        .is_none_or(|id| uuid::Uuid::parse_str(id).is_err())
        || !value["warnings"].is_array()
    {
        return Err(malformed());
    }
    match value["ok"].as_bool() {
        Some(true)
            if exit == Some(0)
                && value.get("error").is_some_and(Value::is_null)
                && value["data"].is_object() =>
        {
            Ok((version.to_owned(), value["data"].clone()))
        }
        Some(false)
            if exit.is_some_and(|c| c != 0) && value.get("data").is_some_and(Value::is_null) =>
        {
            let error_code = value["error"]["code"].as_str().ok_or_else(malformed)?;
            Err(match error_code {
                "mount_required" | "not_attached" | "disabled" => error(ErrorCode::Conflict, "This project has no active ACF mount. Manage mounting explicitly in ACF."),
                "identity_conflict" | "invalid_root" => error(ErrorCode::SecurityBlocked, "ACF rejected the project or storage identity. Check ACF status in the CLI."),
                _ => error(ErrorCode::InternalError, "ACF could not complete this read. Check the project and its grants in the CLI."),
            })
        }
        _ => Err(malformed()),
    }
}

pub fn capabilities(value: Value, exit: Option<i32>) -> Result<ToolCapabilities, ApiError> {
    let (version, data) = envelope(value, exit)?;
    let advertised = data["commands"].as_array().ok_or_else(malformed)?;
    if data["networkByDefault"] != false || data["executesProjectCode"] != false {
        return Err(error(
            ErrorCode::ProtocolMismatch,
            "ACF does not declare the required offline behavior.",
        ));
    }
    let commands: Vec<_> = READ_OPERATIONS
        .into_iter()
        .filter(|name| {
            let mut entries = advertised
                .iter()
                .filter(|cmd| cmd["name"].as_str() == Some(*name));
            entries.next().is_some_and(|cmd| {
                cmd["readOnly"] == true
                    && cmd["writeScope"] == "none"
                    && cmd["requiresNetwork"] == false
            }) && entries.next().is_none()
        })
        .map(|name| CommandCapability {
            name: name.into(),
            read_only: true,
            supports_dry_run: false,
            supports_stream: false,
            supports_cancel: false,
            arguments_schema: json!({"type":"object","additionalProperties":false}),
            extensions: BTreeMap::new(),
        })
        .collect();
    if !commands.iter().any(|cmd| cmd.name == "status") {
        return Err(error(
            ErrorCode::ProtocolMismatch,
            "ACF does not advertise a usable read-only status operation.",
        ));
    }
    Ok(ToolCapabilities {
        protocol_version: "acf/1.0".into(),
        tool: "acf".into(),
        tool_version: version,
        commands,
        dependencies: vec![],
        minimum_gui_version: None,
        extensions: BTreeMap::new(),
    })
}

#[derive(Debug, Serialize)]
pub struct ProjectStatus {
    declared: bool,
    mount: Option<Mount>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Mount {
    active: bool,
    external: bool,
    grants: Vec<Grant>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Grant {
    path: String,
    required: bool,
}

pub fn project_status(data: Value, project: &Path) -> Result<ProjectStatus, ApiError> {
    let reported = data["project"].as_str().ok_or_else(malformed)?;
    if Path::new(reported) != project {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "ACF reported a different project root.",
        ));
    }
    let declared = match data.get("declaration") {
        Some(Value::Null) => false,
        Some(Value::Object(_)) => true,
        _ => return Err(malformed()),
    };
    let mount = serde_json::from_value(data.get("mount").ok_or_else(malformed)?.clone())
        .map_err(|_| malformed())?;
    Ok(ProjectStatus { declared, mount })
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Explanation {
    #[serde(flatten)]
    bundle: ExplainedBundle,
    unavailable: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
struct ExplainedBundle {
    fragments: Vec<SourceReason>,
    deferred: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
struct SourceReason {
    source: Source,
    reason: String,
    required: bool,
}

#[derive(Debug, Deserialize, Serialize)]
struct Source {
    path: String,
    sha256: String,
}

pub fn explanation(data: Value) -> Result<Explanation, ApiError> {
    if data["mode"] != "explanation"
        || !data.get("task").is_some_and(Value::is_null)
        || !data.get("memory").is_some_and(Value::is_null)
    {
        return Err(malformed());
    }
    if !data["bundle"]["fragments"].as_array().is_some_and(|rows| {
        rows.iter()
            .all(|row| row.get("text").is_none_or(Value::is_null))
    }) {
        return Err(malformed());
    }
    Ok(Explanation {
        bundle: serde_json::from_value(data["bundle"].clone()).map_err(|_| malformed())?,
        unavailable: serde_json::from_value(data["unavailable"].clone())
            .map_err(|_| malformed())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_offline_read_operations_are_projected() {
        let packet = json!({"tool":"acf","toolVersion":"1","protocolVersion":"acf/1.0","requestId":uuid::Uuid::new_v4(),"ok":true,"warnings":[],"error":null,"data":{
            "networkByDefault":false,"executesProjectCode":false,"commands":[
                {"name":"status","readOnly":true,"requiresNetwork":false,"writeScope":"none"},
                {"name":"context explain","readOnly":true,"requiresNetwork":true,"writeScope":"none"},
                {"name":"task checkpoint","readOnly":false,"requiresNetwork":false,"writeScope":"local"}
            ]
        }});
        assert_eq!(
            capabilities(packet, Some(0))
                .unwrap()
                .commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["status"]
        );
    }

    #[test]
    fn explanatory_ipc_returns_only_metadata_and_rejects_text() {
        let mut data = json!({"mode":"explanation","task":null,"memory":null,
            "routes":{"omitted":true},"bundle":{"fragments":[{"source":{"path":"guide.md","sha256":"fingerprint"},"reason":"path match","required":false}],"deferred":[]},"unavailable":[]});
        let output = serde_json::to_value(explanation(data.clone()).unwrap()).unwrap();
        assert!(output.get("routes").is_none());
        data["bundle"]["fragments"][0]["text"] = json!("private text");
        assert!(explanation(data).is_err());
    }
}
