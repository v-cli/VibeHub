//! Credential storage boundary. Production backends must use the operating
//! system keyring; tests use `FakeKeyring` and never touch user credentials.

use crate::error::{ApiError, ErrorCode};
use std::collections::HashMap;
use std::sync::Mutex;

pub const KEYRING_UNAVAILABLE: &str = "KEYRING_UNAVAILABLE";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialReference(pub String);

pub trait KeyringAdapter: Send + Sync {
    fn put(&self, secret: &[u8]) -> Result<CredentialReference, ApiError>;
    fn get(&self, reference: &CredentialReference) -> Result<Vec<u8>, ApiError>;
    fn delete(&self, reference: &CredentialReference) -> Result<bool, ApiError>;

    fn test(&self, reference: &CredentialReference) -> Result<(), ApiError> {
        self.get(reference).map(|secret| {
            drop(secret);
        })
    }
}

/// Safe default until the platform keyring dependency is enabled at integration.
/// It never falls back to a file, environment variable, or SQLite.
#[derive(Debug, Default)]
pub struct UnavailableKeyring;

impl KeyringAdapter for UnavailableKeyring {
    fn put(&self, _secret: &[u8]) -> Result<CredentialReference, ApiError> {
        Err(keyring_unavailable())
    }

    fn get(&self, _reference: &CredentialReference) -> Result<Vec<u8>, ApiError> {
        Err(keyring_unavailable())
    }

    fn delete(&self, _reference: &CredentialReference) -> Result<bool, ApiError> {
        Err(keyring_unavailable())
    }
}

#[derive(Default)]
pub struct FakeKeyring {
    values: Mutex<HashMap<String, Vec<u8>>>,
    sequence: Mutex<u64>,
}

impl KeyringAdapter for FakeKeyring {
    fn put(&self, secret: &[u8]) -> Result<CredentialReference, ApiError> {
        if secret.is_empty() {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "Credential value must not be empty.",
            ));
        }
        let mut sequence = self.sequence.lock().map_err(|_| keyring_unavailable())?;
        *sequence += 1;
        let reference = format!("vibegui.test.{sequence}");
        self.values
            .lock()
            .map_err(|_| keyring_unavailable())?
            .insert(reference.clone(), secret.to_vec());
        Ok(CredentialReference(reference))
    }

    fn get(&self, reference: &CredentialReference) -> Result<Vec<u8>, ApiError> {
        self.values
            .lock()
            .map_err(|_| keyring_unavailable())?
            .get(&reference.0)
            .cloned()
            .ok_or_else(|| api_error(ErrorCode::NotFound, "Credential reference was not found."))
    }

    fn delete(&self, reference: &CredentialReference) -> Result<bool, ApiError> {
        Ok(self
            .values
            .lock()
            .map_err(|_| keyring_unavailable())?
            .remove(&reference.0)
            .is_some())
    }
}

fn keyring_unavailable() -> ApiError {
    api_error(
        ErrorCode::KeyringUnavailable,
        "The operating system keyring is unavailable.",
    )
}

fn api_error(code: ErrorCode, message: impl Into<String>) -> ApiError {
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
    fn fake_keyring_supports_reference_lifecycle() {
        let keyring = FakeKeyring::default();
        let reference = keyring.put(b"fake-secret-value").unwrap();
        assert!(!reference.0.contains("fake-secret-value"));
        assert_eq!(keyring.get(&reference).unwrap(), b"fake-secret-value");
        keyring.test(&reference).unwrap();
        assert!(keyring.delete(&reference).unwrap());
        assert_eq!(
            keyring.get(&reference).unwrap_err().code,
            ErrorCode::NotFound
        );
    }

    #[test]
    fn unavailable_backend_has_stable_error_and_no_fallback() {
        let error = UnavailableKeyring.put(b"must-not-be-written").unwrap_err();
        assert_eq!(error.code, ErrorCode::KeyringUnavailable);
        assert_eq!(KEYRING_UNAVAILABLE, "KEYRING_UNAVAILABLE");
    }
}
