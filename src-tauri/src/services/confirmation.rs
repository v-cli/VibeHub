//! Ephemeral, single-use confirmation tokens bound to an operation plan hash.
//! Tokens and impact summaries are intentionally kept out of durable storage.

use crate::security::redact::redact;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationChallenge {
    pub token: String,
    pub task_id: String,
    pub impact_summary: String,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmationError {
    NotFoundOrUsed,
    Expired,
    PlanChanged,
}

struct StoredConfirmation {
    task_id: String,
    impact_summary: String,
    operation_hash: blake3::Hash,
    expires_at_ms: u64,
}

#[derive(Default)]
pub struct ConfirmationStore {
    entries: Mutex<HashMap<String, StoredConfirmation>>,
}

impl ConfirmationStore {
    pub fn issue(
        &self,
        task_id: impl Into<String>,
        impact_summary: impl AsRef<str>,
        operation_plan: &[u8],
        ttl: Duration,
    ) -> ConfirmationChallenge {
        self.issue_at(task_id, impact_summary, operation_plan, ttl, unix_time_ms())
    }

    pub fn consume(&self, token: &str, operation_plan: &[u8]) -> Result<String, ConfirmationError> {
        self.consume_at(token, operation_plan, unix_time_ms())
    }

    fn issue_at(
        &self,
        task_id: impl Into<String>,
        impact_summary: impl AsRef<str>,
        operation_plan: &[u8],
        ttl: Duration,
        now_ms: u64,
    ) -> ConfirmationChallenge {
        let token = Uuid::new_v4().to_string();
        let task_id = task_id.into();
        let impact_summary = redact(impact_summary.as_ref());
        let expires_at_ms = now_ms.saturating_add(ttl.as_millis().min(u128::from(u64::MAX)) as u64);
        self.entries
            .lock()
            .expect("confirmation store mutex poisoned")
            .insert(
                token.clone(),
                StoredConfirmation {
                    task_id: task_id.clone(),
                    impact_summary: impact_summary.clone(),
                    operation_hash: blake3::hash(operation_plan),
                    expires_at_ms,
                },
            );
        ConfirmationChallenge {
            token,
            task_id,
            impact_summary,
            expires_at_ms,
        }
    }

    fn consume_at(
        &self,
        token: &str,
        operation_plan: &[u8],
        now_ms: u64,
    ) -> Result<String, ConfirmationError> {
        // Removal before validation guarantees one attempt and prevents replay,
        // including replay of expired or stale-plan confirmations.
        let stored = self
            .entries
            .lock()
            .expect("confirmation store mutex poisoned")
            .remove(token)
            .ok_or(ConfirmationError::NotFoundOrUsed)?;
        if now_ms > stored.expires_at_ms {
            return Err(ConfirmationError::Expired);
        }
        if blake3::hash(operation_plan) != stored.operation_hash {
            return Err(ConfirmationError::PlanChanged);
        }
        Ok(stored.task_id)
    }

    pub fn purge_expired(&self) -> usize {
        let now = unix_time_ms();
        let mut entries = self
            .entries
            .lock()
            .expect("confirmation store mutex poisoned");
        let before = entries.len();
        entries.retain(|_, entry| entry.expires_at_ms >= now);
        before - entries.len()
    }

    pub fn impact_summary(&self, token: &str) -> Option<String> {
        self.entries
            .lock()
            .expect("confirmation store mutex poisoned")
            .get(token)
            .map(|entry| entry.impact_summary.clone())
    }
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_single_use_and_bound_to_plan() {
        let store = ConfirmationStore::default();
        let challenge = store.issue_at(
            "task-1",
            "Copy 2 files; token=secret",
            b"plan-a",
            Duration::from_secs(60),
            1_000,
        );
        assert!(!challenge.impact_summary.contains("secret"));
        assert_eq!(
            store.consume_at(&challenge.token, b"plan-a", 1_001),
            Ok("task-1".to_owned())
        );
        assert_eq!(
            store.consume_at(&challenge.token, b"plan-a", 1_002),
            Err(ConfirmationError::NotFoundOrUsed)
        );
    }

    #[test]
    fn changed_plan_and_expiry_invalidate_confirmation() {
        let store = ConfirmationStore::default();
        let changed = store.issue_at(
            "task-1",
            "impact",
            b"plan-a",
            Duration::from_millis(50),
            1_000,
        );
        assert_eq!(
            store.consume_at(&changed.token, b"plan-b", 1_010),
            Err(ConfirmationError::PlanChanged)
        );
        let expired = store.issue_at(
            "task-2",
            "impact",
            b"plan",
            Duration::from_millis(50),
            1_000,
        );
        assert_eq!(
            store.consume_at(&expired.token, b"plan", 1_051),
            Err(ConfirmationError::Expired)
        );
    }
}
