use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Stable application error codes. UI logic must never branch on messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidArgument,
    NotFound,
    PathInvalid,
    Conflict,
    NetworkError,
    DependencyMissing,
    ProtocolMismatch,
    MalformedOutput,
    OutputLimitExceeded,
    AuthRequired,
    KeyringUnavailable,
    SecurityBlocked,
    ProcessTimeout,
    ProcessCancelled,
    IoError,
    DatabaseError,
    InternalError,
}

/// A stable serializable error suitable for IPC and CLI protocol boundaries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<BTreeMap<String, Value>>,
}

/// A non-fatal issue returned alongside usable data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiWarning {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<BTreeMap<String, Value>>,
}
