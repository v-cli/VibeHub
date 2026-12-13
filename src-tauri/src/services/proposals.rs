//! Draft-only proposal contract. Providers receive text and public operation
//! summaries, never process handles, filesystem paths, results, or approvals.
use crate::error::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ProposalContext {
    VrExclude,
    LocalTools,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalRequest {
    pub context: ProposalContext,
    pub message: String,
}

/// Full provider-visible representation. Intentionally no manifest, argv or digest.
#[derive(Debug)]
pub(crate) struct Candidate {
    pub tool_id: String,
    pub operation_id: String,
    pub label: String,
}

pub(crate) struct LocalCandidate {
    pub summary: Candidate,
    pub manifest_digest: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum ProviderDraft {
    VrExclude {
        glob: String,
    },
    #[serde(rename_all = "camelCase")]
    LocalOperation {
        tool_id: String,
        operation_id: String,
    },
    Clarify {},
}

/// Validated handoff. Nothing in this result can serve as user approval.
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Proposal {
    VrExclude {
        glob: String,
    },
    #[serde(rename_all = "camelCase")]
    LocalOperation {
        tool_id: String,
        operation_id: String,
        manifest_digest: String,
        label: String,
    },
    Clarify {
        message: &'static str,
    },
}

pub(crate) trait ProposalProvider {
    fn suggest(
        &self,
        context: ProposalContext,
        message: &str,
        candidates: &[&Candidate],
    ) -> ProviderDraft;
}

/// No ML or network. This intentionally small interpreter exists to exercise
/// the same typed provider/host boundary later used by a real model.
pub(crate) struct OfflinePrototype;

impl ProposalProvider for OfflinePrototype {
    fn suggest(
        &self,
        context: ProposalContext,
        message: &str,
        candidates: &[&Candidate],
    ) -> ProviderDraft {
        match context {
            ProposalContext::VrExclude => message
                .strip_prefix("以后不要把这个项目的")
                .and_then(|phrase| phrase.trim_end_matches('。').strip_suffix("同步到 Git"))
                .or_else(|| {
                    ["exclude ", "Exclude ", "排除", "忽略"]
                        .into_iter()
                        .find_map(|prefix| message.strip_prefix(prefix))
                        .map(|phrase| phrase.strip_suffix(" from sync").unwrap_or(phrase))
                })
                .map(str::trim)
                .map(|s| {
                    s.strip_prefix('`')
                        .and_then(|s| s.strip_suffix('`'))
                        .unwrap_or(s)
                })
                .filter(|glob| valid_glob(glob))
                .map_or(ProviderDraft::Clarify {}, |glob| ProviderDraft::VrExclude {
                    glob: glob.into(),
                }),
            ProposalContext::LocalTools => {
                let message = message.strip_prefix("run ").unwrap_or(message);
                let mut matches = candidates.iter().filter(|c| {
                    c.label.eq_ignore_ascii_case(message)
                        || format!("{}/{}", c.tool_id, c.operation_id).eq_ignore_ascii_case(message)
                });
                match (matches.next(), matches.next()) {
                    (Some(item), None) => ProviderDraft::LocalOperation {
                        tool_id: item.tool_id.clone(),
                        operation_id: item.operation_id.clone(),
                    },
                    _ => ProviderDraft::Clarify {},
                }
            }
        }
    }
}

pub(crate) fn propose(
    provider: &impl ProposalProvider,
    request: &ProposalRequest,
    catalog: &[LocalCandidate],
) -> Result<Proposal, ApiError> {
    let message = request.message.trim();
    if request.message.len() > 2048 || message.is_empty() || message.chars().any(char::is_control) {
        return Err(error(
            ErrorCode::InvalidArgument,
            "Enter one short request (at most 2048 UTF-8 bytes).",
        ));
    }
    let candidates: Vec<_> = catalog.iter().map(|item| &item.summary).collect();
    match (request.context, provider.suggest(request.context, message, &candidates)) {
        (ProposalContext::VrExclude, ProviderDraft::VrExclude { glob }) if valid_glob(&glob) => Ok(Proposal::VrExclude { glob }),
        (ProposalContext::LocalTools, ProviderDraft::LocalOperation { tool_id, operation_id }) => {
            let current = catalog.iter().find(|item| item.summary.tool_id == tool_id && item.summary.operation_id == operation_id)
                .ok_or_else(invalid_draft)?;
            Ok(Proposal::LocalOperation { tool_id, operation_id, manifest_digest: current.manifest_digest.clone(), label: current.summary.label.clone() })
        }
        (ProposalContext::VrExclude, ProviderDraft::Clarify {}) => Ok(Proposal::Clarify {
            message: "Give one relative glob, for example: exclude `.docs-private/`. Choose scope yourself in the manual form.",
        }),
        (ProposalContext::LocalTools, ProviderDraft::Clarify {}) => Ok(Proposal::Clarify {
            message: "Use the exact label of one enabled operation or its tool-id/operation-id. If several operations share a label, use the IDs.",
        }),
        _ => Err(invalid_draft()),
    }
}

// A conservative subset for proposals only. The existing VR preview still
// performs authoritative policy validation; manual input supports its full syntax.
fn valid_glob(glob: &str) -> bool {
    let trimmed = glob.strip_suffix('/').unwrap_or(glob);
    !trimmed.is_empty()
        && trimmed.len() <= 1024
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/*?".contains(&b))
        && trimmed
            .split('/')
            .all(|component| !matches!(component, "" | "." | ".."))
}

fn invalid_draft() -> ApiError {
    error(
        ErrorCode::SecurityBlocked,
        "The proposal does not match an available operation or valid draft parameters.",
    )
}

fn error(code: ErrorCode, message: &str) -> ApiError {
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
    use serde_json::json;

    fn request(context: ProposalContext, message: &str) -> ProposalRequest {
        ProposalRequest {
            context,
            message: message.into(),
        }
    }

    #[test]
    fn offline_exclusion_and_clarification_do_not_select_write_scope() {
        for message in [
            "exclude `.docs-private/`",
            "排除 .docs-private/",
            "Exclude `.docs-private/` from sync",
            "以后不要把这个项目的 .docs-private/ 同步到 Git。",
        ] {
            let result = propose(
                &OfflinePrototype,
                &request(ProposalContext::VrExclude, message),
                &[],
            )
            .unwrap();
            assert_eq!(
                serde_json::to_value(result).unwrap(),
                json!({"kind":"vr-exclude","glob":".docs-private/"})
            );
        }
        for message in [
            "exclude ../outside",
            "exclude cache/ and push",
            "exclude /root",
            "exclude one; git push",
        ] {
            assert!(matches!(
                propose(
                    &OfflinePrototype,
                    &request(ProposalContext::VrExclude, message),
                    &[]
                ),
                Ok(Proposal::Clarify { .. })
            ));
        }
    }

    #[test]
    fn schema_and_host_reject_unregistered_capabilities() {
        for payload in [
            json!({"kind":"vr-exclude","glob":"cache/","confirmationId":"fake"}),
            json!({"kind":"local-operation","toolId":"x","operationId":"y","inputPath":"/outside"}),
            json!({"kind":"run-shell","command":"git push"}),
        ] {
            assert!(serde_json::from_value::<ProviderDraft>(payload).is_err());
        }
        assert!(serde_json::from_value::<ProposalRequest>(
            json!({"context":"local-tools","message":"keys","candidates":[]})
        )
        .is_err());
        struct Untrusted;
        impl ProposalProvider for Untrusted {
            fn suggest(&self, _: ProposalContext, _: &str, _: &[&Candidate]) -> ProviderDraft {
                ProviderDraft::LocalOperation {
                    tool_id: "unknown".into(),
                    operation_id: "unregistered".into(),
                }
            }
        }
        for context in [ProposalContext::LocalTools, ProposalContext::VrExclude] {
            assert_eq!(
                propose(&Untrusted, &request(context, "suggest"), &[])
                    .unwrap_err()
                    .code,
                ErrorCode::SecurityBlocked
            );
        }
    }

    #[test]
    fn only_unique_matching_catalog_entries_produce_local_handoffs() {
        let catalog = ["tool-a", "tool-b"].map(|id| LocalCandidate {
            summary: Candidate {
                tool_id: id.into(),
                operation_id: "inspect".into(),
                label: "Inspect data".into(),
            },
            manifest_digest: format!("digest-{id}"),
        });
        assert!(matches!(
            propose(
                &OfflinePrototype,
                &request(ProposalContext::LocalTools, "Inspect data"),
                &catalog
            ),
            Ok(Proposal::Clarify { .. })
        ));
        let proposal = propose(
            &OfflinePrototype,
            &request(ProposalContext::LocalTools, "tool-b/inspect"),
            &catalog,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(proposal).unwrap(),
            json!({"kind":"local-operation","toolId":"tool-b","operationId":"inspect","manifestDigest":"digest-tool-b","label":"Inspect data"})
        );
    }
}
