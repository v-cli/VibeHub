use crate::error::{ApiError, ErrorCode};
use std::collections::BTreeMap;
use std::fmt;

/// Repository error with a stable public representation.
///
/// The internal diagnostic is intentionally excluded from `Display` and the
/// public API error. It may only be sent to a controlled diagnostic sink.
pub struct RepositoryError {
    public_code: ErrorCode,
    public_message: &'static str,
    diagnostic: Option<String>,
}

impl RepositoryError {
    pub(crate) fn database(error: impl fmt::Display) -> Self {
        Self {
            public_code: ErrorCode::DatabaseError,
            public_message: "The local database operation failed.",
            diagnostic: Some(error.to_string()),
        }
    }

    pub(crate) fn invalid(message: &'static str) -> Self {
        Self {
            public_code: ErrorCode::InvalidArgument,
            public_message: message,
            diagnostic: None,
        }
    }

    pub(crate) fn not_found(message: &'static str) -> Self {
        Self {
            public_code: ErrorCode::NotFound,
            public_message: message,
            diagnostic: None,
        }
    }

    pub(crate) fn conflict(message: &'static str) -> Self {
        Self {
            public_code: ErrorCode::Conflict,
            public_message: message,
            diagnostic: None,
        }
    }

    pub(crate) fn cancelled() -> Self {
        Self {
            public_code: ErrorCode::ProcessCancelled,
            public_message: "The project index refresh was cancelled.",
            diagnostic: None,
        }
    }

    pub fn code(&self) -> ErrorCode {
        self.public_code
    }

    pub fn to_api_error(&self) -> ApiError {
        ApiError {
            code: self.public_code,
            message: self.public_message.to_owned(),
            retryable: self.public_code == ErrorCode::DatabaseError,
            details: None::<BTreeMap<_, _>>,
        }
    }

    /// Available only inside the crate for a future controlled diagnostic sink.
    #[allow(dead_code)]
    pub(crate) fn diagnostic(&self) -> Option<&str> {
        self.diagnostic.as_deref()
    }
}

impl fmt::Debug for RepositoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RepositoryError")
            .field("public_code", &self.public_code)
            .field("public_message", &self.public_message)
            .field(
                "diagnostic",
                &self.diagnostic.as_ref().map(|_| "[CONTROLLED]"),
            )
            .finish()
    }
}

impl fmt::Display for RepositoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.public_message)
    }
}

impl std::error::Error for RepositoryError {}

pub type RepositoryResult<T> = Result<T, RepositoryError>;
