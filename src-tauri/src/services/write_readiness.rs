//! Fail-closed production readiness gate. No environment-variable bypass.
use crate::error::{ApiError, ErrorCode};

pub fn require_recoverable_writes() -> Result<(), ApiError> {
    Err(ApiError {
        code: ErrorCode::SecurityBlocked,
        message: "Write operation is disabled in this build: profile enforcement, verified pre-write snapshots and durable recovery are not yet integrated. Read-only previews remain available.".to_owned(),
        retryable: false,
        details: None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn experimental_writes_fail_closed() {
        assert!(super::require_recoverable_writes().is_err());
    }
}
