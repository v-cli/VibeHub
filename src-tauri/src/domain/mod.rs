use serde::{Deserialize, Serialize};

pub mod snapshot;
pub mod sync;

pub mod workspace;

pub use crate::error::{ApiError, ApiWarning, ErrorCode};

/// Success or failure envelope returned by every public IPC command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ApiResult<T> {
    Success {
        ok: bool,
        data: T,
        warnings: Vec<ApiWarning>,
        #[serde(rename = "requestId")]
        request_id: String,
    },
    Failure {
        ok: bool,
        error: ApiError,
        warnings: Vec<ApiWarning>,
        #[serde(rename = "requestId")]
        request_id: String,
    },
}

impl<T> ApiResult<T> {
    pub fn success(data: T, request_id: impl Into<String>) -> Self {
        Self::Success {
            ok: true,
            data,
            warnings: Vec::new(),
            request_id: request_id.into(),
        }
    }

    pub fn failure(error: ApiError, request_id: impl Into<String>) -> Self {
        Self::Failure {
            ok: false,
            error,
            warnings: Vec::new(),
            request_id: request_id.into(),
        }
    }
}

/// Minimal immutable metadata exposed by the bootstrap command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapInfo {
    pub app_name: String,
    pub app_version: String,
    pub protocol_version: String,
}

/// A single JSON result emitted by a Protocol v1 compatible CLI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolProtocolResult<T> {
    pub protocol_version: String,
    pub tool: String,
    pub tool_version: String,
    pub request_id: String,
    pub ok: bool,
    pub data: Option<T>,
    pub warnings: Vec<ApiWarning>,
    pub error: Option<ApiError>,
}
