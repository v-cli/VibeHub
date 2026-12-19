use super::{atlas_read::public_failure, AppState};
use crate::{
    atlas_protocol::{Directory, DirectoryKind, DirectoryRow, ReadFailure},
    domain::ApiResult,
    repositories::{GitIdentityRepository, TaskRepository},
};

fn read<T>(result: ApiResult<T>) -> Result<T, ReadFailure> {
    match result {
        ApiResult::Success { data, .. } => Ok(data),
        ApiResult::Failure { error, .. } => Err(public_failure(error)),
    }
}

impl AppState {
    pub(super) async fn atlas_directory(
        &self,
        kind: DirectoryKind,
    ) -> Result<Directory, ReadFailure> {
        let mut notices = Vec::new();
        let rows = match kind {
            DirectoryKind::Accounts => {
                let mut rows: Vec<_> = self
                    .repository
                    .list_git_identities()
                    .map_err(|_| ReadFailure::Unavailable)?
                    .into_iter()
                    .map(|id| DirectoryRow {
                        id: format!("author:{}", id.id),
                        group: "Git authors".into(),
                        label: id.name,
                        summary: "Registered local identity".into(),
                        facts: vec![
                            ("Provider".into(), id.provider),
                            ("Host".into(), id.host),
                            (
                                "Author".into(),
                                id.commit_author_name
                                    .unwrap_or_else(|| "Not configured".into()),
                            ),
                        ],
                    })
                    .collect();
                match self.atlas_service_accounts().await {
                    Ok(accounts) => rows.extend(accounts.into_iter().map(|account| DirectoryRow {
                        id: format!("vr:{}", account.alias), group: "Service accounts".into(), label: account.alias,
                        summary: format!("{} · offline VR record", account.login),
                        facts: vec![("Login".into(), account.login), ("Recorded subject".into(), account.subject)],
                    })),
                    Err(error) => notices.push(match public_failure(error) {
                        ReadFailure::CapabilityUnavailable => "Service accounts require an approved VibeRemote with offline account listing. Git authors are read separately.".into(),
                        _ => "VibeRemote account records could not be read. Git authors are read separately.".into(),
                    }),
                }
                notices.push(
                    "Local records do not establish current account access or Git permissions."
                        .into(),
                );
                rows
            }
            DirectoryKind::Tools => {
                notices.push("Showing the candidate's recorded inventory. No scan or tool execution was performed. Agent discovery is not connected.".into());
                read(self.list_tools())?
                    .into_iter()
                    .map(|tool| {
                        let mut facts = Vec::new();
                        if let Some(version) = tool.version {
                            facts.push(("Recorded version".into(), version));
                        }
                        facts.push((
                            "Capabilities".into(),
                            if tool.capabilities.is_empty() {
                                "None recorded".into()
                            } else {
                                tool.capabilities.join(", ")
                            },
                        ));
                        DirectoryRow {
                            group: if matches!(tool.id.as_str(), "git" | "gh") {
                                "Third-party CLI"
                            } else {
                                "v-cli"
                            }
                            .into(),
                            id: tool.id,
                            label: tool.name,
                            summary: if tool.path.is_none() {
                                "No recorded installation".into()
                            } else {
                                format!("Recorded health: {}", tool.health)
                            },
                            facts,
                        }
                    })
                    .collect()
            }
            DirectoryKind::Workspaces => read(self.list_workspace_roots())?
                .into_iter()
                .map(|root| DirectoryRow {
                    id: root.id,
                    group: "Workspace roots".into(),
                    label: root.name,
                    summary: if root.enabled { "Enabled" } else { "Disabled" }.into(),
                    facts: vec![
                        ("Type".into(), format!("{:?}", root.root_type)),
                        (
                            "Registered directory".into(),
                            root.path.display().to_string(),
                        ),
                    ],
                })
                .collect(),
            DirectoryKind::Tasks => {
                notices.push("Candidate-local task index. This is not the handoff session Journal or a complete audit trail.".into());
                self.repository
                    .list_tasks()
                    .map_err(|_| ReadFailure::Unavailable)?
                    .into_iter()
                    .map(|task| DirectoryRow {
                        id: task.id,
                        group: "Local tasks".into(),
                        label: task.task_type,
                        summary: format!("{:?}", task.status),
                        facts: vec![("Created".into(), task.created_at)],
                    })
                    .collect()
            }
            DirectoryKind::Automation => read(self.list_automation_definitions())?
                .into_iter()
                .map(|definition| DirectoryRow {
                    id: definition.id,
                    group: "Automation definitions".into(),
                    label: definition.name,
                    summary: if definition.enabled {
                        "Enabled"
                    } else {
                        "Disabled"
                    }
                    .into(),
                    facts: vec![("Steps".into(), definition.steps.len().to_string())],
                })
                .collect(),
        };
        Ok(Directory {
            kind,
            rows,
            notices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repositories::{GitAuthMethod, GitIdentity, SigningMethod};

    #[tokio::test]
    async fn directory_projects_only_display_fields_and_reports_missing_capability() {
        let root = tempfile::tempdir().unwrap();
        let state = AppState::open_atlas(root.path().join("candidate")).unwrap();
        state
            .repository
            .create_git_identity(&GitIdentity {
                id: "author".into(),
                name: "Test author".into(),
                provider: "github".into(),
                host: "github.com".into(),
                username: None,
                email: None,
                auth_method: GitAuthMethod::TokenReference,
                credential_reference: Some("private-handle".into()),
                ssh_host_alias: None,
                commit_author_name: Some("Fixture author".into()),
                commit_author_email: Some("author@example.test".into()),
                signing_method: SigningMethod::None,
                signing_key_reference: None,
                created_at: "2026-01-01T00:00:00Z".into(),
                updated_at: "2026-01-01T00:00:00Z".into(),
            })
            .unwrap();
        let directory = state
            .atlas_directory(DirectoryKind::Accounts)
            .await
            .unwrap();
        assert_eq!(directory.rows.len(), 1);
        assert!(directory
            .notices
            .iter()
            .any(|notice| notice.contains("approved VibeRemote")));
        let json = serde_json::to_string(&directory).unwrap();
        assert!(json.contains("Fixture author"));
        assert!(!json.contains("private-handle") && !json.contains("author@example.test"));
        let tools = state.atlas_directory(DirectoryKind::Tools).await.unwrap();
        assert!(tools
            .rows
            .iter()
            .all(|row| row.summary == "No recorded installation"));
        assert!(state
            .atlas_directory(DirectoryKind::Tasks)
            .await
            .unwrap()
            .rows
            .is_empty());
    }
}
