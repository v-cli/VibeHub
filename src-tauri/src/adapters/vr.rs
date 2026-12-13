//! Structured VibeRemote (`vr`) status/doctor response mapping.
//!
//! Command preparation remains capability-driven in `adapters::command`; this module validates
//! read-only JSON results and maps stable business error categories.

use crate::error::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VrStatus {
    pub repository: String,
    #[serde(default)]
    pub remotes: Vec<VrRemoteStatus>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VrRemoteStatus {
    pub name: String,
    pub provider: Option<String>,
    pub default_branch: Option<String>,
    pub authenticated: Option<bool>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VrDoctor {
    #[serde(default)]
    pub checks: Vec<VrDoctorCheck>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VrDoctorCheck {
    pub id: String,
    pub status: String,
    pub summary: String,
    pub error_code: Option<String>,
    pub suggested_plan: Option<String>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

pub fn parse_status(bytes: &[u8]) -> Result<VrStatus, ApiError> {
    parse(bytes, "vr status")
}

pub fn parse_doctor(bytes: &[u8]) -> Result<VrDoctor, ApiError> {
    parse(bytes, "vr doctor")
}

pub fn map_vr_error(code: &str, message: impl Into<String>) -> ApiError {
    let code = match code.to_ascii_uppercase().as_str() {
        "AUTH" | "AUTH_REQUIRED" | "UNAUTHORIZED" => ErrorCode::AuthRequired,
        "NETWORK" | "NETWORK_ERROR" | "TIMEOUT" => ErrorCode::NetworkError,
        "ALREADY_EXISTS" | "CONFLICT" | "DIVERGED" | "DIRTY_WORKTREE" | "STALE_PLAN"
        | "PLAN_STALE" | "STATE_BUSY" => ErrorCode::Conflict,
        "DEPENDENCY" | "DEPENDENCY_MISSING" | "GIT_MISSING" => ErrorCode::DependencyMissing,
        "PROTOCOL_MISMATCH" => ErrorCode::ProtocolMismatch,
        "INVALID_ARGUMENT" => ErrorCode::InvalidArgument,
        "NOT_FOUND" => ErrorCode::NotFound,
        "SECURITY_BLOCKED" => ErrorCode::SecurityBlocked,
        "UNSUPPORTED_OPERATION" => ErrorCode::ProtocolMismatch,
        _ => ErrorCode::InternalError,
    };
    ApiError {
        code,
        message: message.into(),
        retryable: code == ErrorCode::NetworkError,
        details: None,
    }
}

fn parse<T: for<'de> Deserialize<'de>>(bytes: &[u8], operation: &str) -> Result<T, ApiError> {
    serde_json::from_slice(bytes).map_err(|_| ApiError {
        code: ErrorCode::MalformedOutput,
        message: format!("{operation} returned malformed JSON."),
        retryable: false,
        details: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_and_preserves_extensions() {
        let status = parse_status(
            br#"{"repository":"/repo","remotes":[{"name":"origin","provider":"gitea","authenticated":true,"futureField":1}],"futureTop":true}"#,
        )
        .unwrap();
        assert_eq!(status.remotes[0].name, "origin");
        assert_eq!(status.remotes[0].extensions["futureField"], 1);
        assert_eq!(status.extensions["futureTop"], true);
    }

    #[test]
    fn maps_stable_error_families() {
        assert_eq!(map_vr_error("AUTH", "x").code, ErrorCode::AuthRequired);
        assert_eq!(map_vr_error("NETWORK", "x").code, ErrorCode::NetworkError);
        assert_eq!(map_vr_error("DIVERGED", "x").code, ErrorCode::Conflict);
        assert_eq!(
            map_vr_error("GIT_MISSING", "x").code,
            ErrorCode::DependencyMissing
        );
    }

    #[test]
    fn rejects_malformed_doctor_json() {
        assert_eq!(
            parse_doctor(b"not-json").unwrap_err().code,
            ErrorCode::MalformedOutput
        );
    }
}
