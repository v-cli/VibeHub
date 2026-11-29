//! Update eligibility policy. Download/install integration must call this gate so
//! releases never interrupt destructive work or silently cross channels.

use crate::repositories::{Task, TaskStatus};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    Stable,
    Staged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateDecision {
    Allowed,
    Deferred { blocking_task_ids: Vec<String> },
    Offline,
}

pub fn update_decision(
    online: bool,
    requested_channel: UpdateChannel,
    configured_channel: UpdateChannel,
    tasks: &[Task],
) -> UpdateDecision {
    if !online {
        return UpdateDecision::Offline;
    }
    if requested_channel != configured_channel {
        return UpdateDecision::Deferred {
            blocking_task_ids: Vec::new(),
        };
    }
    let blocking_task_ids = tasks
        .iter()
        .filter(|task| {
            task.risk_level == "destructive"
                && matches!(
                    task.status,
                    TaskStatus::Queued | TaskStatus::Running | TaskStatus::WaitingConfirmation
                )
        })
        .map(|task| task.id.clone())
        .collect::<Vec<_>>();
    if blocking_task_ids.is_empty() {
        UpdateDecision::Allowed
    } else {
        UpdateDecision::Deferred { blocking_task_ids }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, risk: &str, status: TaskStatus) -> Task {
        Task {
            id: id.to_owned(),
            request_id: format!("request-{id}"),
            task_type: "sync_apply".to_owned(),
            project_id: None,
            status,
            risk_level: risk.to_owned(),
            progress: 0.5,
            command_preview: "safe preview".to_owned(),
            created_at: "2026-08-22T00:00:00Z".to_owned(),
            started_at: None,
            finished_at: None,
            error_code: None,
        }
    }

    #[test]
    fn active_destructive_work_defers_installation() {
        let tasks = vec![
            task("safe", "read_only", TaskStatus::Running),
            task("danger", "destructive", TaskStatus::WaitingConfirmation),
        ];
        assert_eq!(
            update_decision(true, UpdateChannel::Stable, UpdateChannel::Stable, &tasks),
            UpdateDecision::Deferred {
                blocking_task_ids: vec!["danger".to_owned()]
            }
        );
    }

    #[test]
    fn offline_and_channel_mismatch_are_non_destructive() {
        assert_eq!(
            update_decision(false, UpdateChannel::Stable, UpdateChannel::Stable, &[]),
            UpdateDecision::Offline
        );
        assert_eq!(
            update_decision(true, UpdateChannel::Staged, UpdateChannel::Stable, &[]),
            UpdateDecision::Deferred {
                blocking_task_ids: Vec::new()
            }
        );
    }
}
