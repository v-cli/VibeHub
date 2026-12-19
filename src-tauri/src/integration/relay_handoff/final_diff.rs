//! Bounded Final diff. Do not turn an unreadable/protected diff into an empty patch.
use super::{
    conflict, digest, invalid, is_digest, relative, ApiError, AppState, PlanBinding, Value,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinalDiff {
    pub(super) review_id: Option<Uuid>,
    pub(super) copied: usize,
    plan_id: String,
    branch: Option<String>,
    unstaged: Vec<String>,
    untracked: Vec<String>,
    staged_only: usize,
    hidden_changes: usize,
    patch: Option<String>,
    unavailable: Option<String>,
    #[serde(skip)]
    seal: blake3::Hash,
}
impl From<FinalDiff> for crate::atlas_protocol::FinalHandoff {
    fn from(diff: FinalDiff) -> Self {
        Self {
            review_id: diff.review_id.map(|id| id.to_string()),
            plan_id: diff.plan_id,
            branch: diff.branch,
            copied: diff.copied,
            unstaged: diff.unstaged,
            untracked: diff.untracked,
            staged_only: diff.staged_only,
            hidden_changes: diff.hidden_changes,
            patch: diff.patch,
            unavailable: diff.unavailable,
        }
    }
}

impl FinalDiff {
    pub(super) fn complete(&self) -> bool {
        self.unavailable.is_none()
    }
    pub(super) fn digest(&self) -> blake3::Hash {
        self.seal
    }
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.unstaged.len(), self.untracked.len())
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StatusRow {
    path: String,
    index_status: String,
    worktree_status: String,
    policy_disposition: String,
}
pub(super) fn check_status(pair_id: &str, status: &Value) -> Result<Vec<StatusRow>, ApiError> {
    let identity = &status["identity"];
    if identity["pairId"] != pair_id
        || identity["authenticationVerified"] != false
        || identity["authorizationGranted"] != false
        || status["remoteChecked"] != false
    {
        return Err(invalid());
    }
    let rows: Vec<StatusRow> =
        serde_json::from_value(status["entries"].clone()).map_err(|_| invalid())?;
    let mut seen = HashSet::new();
    let code = |v: &str| v.len() == 1 && " MADRCUT?!".contains(v);
    if status["clean"].as_bool() != Some(rows.is_empty())
        || rows.iter().any(|r| {
            !relative(&r.path)
                || !seen.insert(&r.path)
                || !code(&r.index_status)
                || !code(&r.worktree_status)
        })
    {
        return Err(invalid());
    }
    Ok(rows)
}
impl AppState {
    pub(super) async fn read_final_diff(&self, plan: &PlanBinding) -> Result<FinalDiff, ApiError> {
        let pair = &plan.target.pair.id;
        let status = self
            .call_handoff(&plan.engine, &["git", "status", pair])
            .await?;
        let rows = check_status(pair, &status)?;
        let branch = serde_json::from_value(
            status["identity"]
                .get("branch")
                .ok_or_else(invalid)?
                .clone(),
        )
        .map_err(|_| invalid())?;
        let mut output = FinalDiff {
            review_id: None,
            copied: 0,
            plan_id: plan.plan_id.clone(),
            branch,
            unstaged: Vec::new(),
            untracked: Vec::new(),
            staged_only: 0,
            hidden_changes: 0,
            patch: None,
            unavailable: None,
            seal: blake3::hash(b""),
        };
        let mut paths = Vec::new();
        for row in rows {
            if row.worktree_status == " " {
                output.staged_only += 1;
                continue;
            }
            if row.policy_disposition != "managed" {
                output.hidden_changes += 1;
                continue;
            }
            if row.index_status == "U"
                || row.worktree_status == "U"
                || matches!(
                    (row.index_status.as_str(), row.worktree_status.as_str()),
                    ("A", "A") | ("D", "D")
                )
            {
                output.unavailable = Some("Unmerged paths need independent review.".into());
                continue;
            }
            paths.push(row.path.clone());
            if row.index_status == "?" && row.worktree_status == "?" {
                output.untracked.push(row.path);
            } else {
                output.unstaged.push(row.path);
            }
        }
        paths.sort_unstable();
        if output.hidden_changes > 0 {
            output.unavailable=Some("Some unstaged or untracked paths are outside VR's managed scope. Relay cannot review them.".into());
        }
        let mut proof = Value::Null;
        if paths.len() > 256 {
            output.unavailable = Some(
                "More than 256 managed paths need review. The diff would be incomplete.".into(),
            );
        } else if !paths.is_empty() {
            let args: Vec<_> = paths.iter().map(|path| format!("--path={path}")).collect();
            let argv: Vec<_> = ["git", "diff", pair.as_str()]
                .into_iter()
                .chain(args.iter().map(String::as_str))
                .collect();
            match self.call_handoff(&plan.engine, &argv).await {
                Ok(diff) => {
                    let patch = diff["patch"].as_str();
                    let valid = patch.is_some_and(|patch| patch.len() <= 512 * 1024)
                        && diff["cached"] == false
                        && diff["paths"] == serde_json::json!(paths)
                        && diff["identity"] == status["identity"]
                        && diff["untrackedContentsIncluded"] == false
                        && diff["worktreeReviewHash"].as_str().is_some_and(is_digest);
                    if !valid {
                        output.unavailable=Some("VR's diff readout is incomplete, oversized or does not match Git status.".into());
                    } else {
                        let patch = patch.expect("validated");
                        if patch
                            .lines()
                            .filter(|line| line.starts_with("diff --git "))
                            .count()
                            != output.unstaged.len()
                            || patch.lines().any(|line| {
                                line.starts_with("Binary files ") || line == "GIT binary patch"
                            })
                        {
                            output.unavailable=Some("Some tracked changes have no reviewable text patch (for example, binary files).".into());
                        }
                        if !patch.is_empty() {
                            output.patch = Some(patch.into());
                        }
                        proof = diff;
                    }
                }
                Err(_) => {
                    output.unavailable=Some("VR could not read a complete managed diff. Inspect the worktree independently and read Final diff again.".into());
                }
            }
        }
        let after = self
            .call_handoff(&plan.engine, &["git", "status", pair])
            .await?;
        if after != status {
            return Err(conflict(
                "Working tree status or index changed while reading Final diff. Read it again.",
            ));
        }
        output.seal = digest(&serde_json::json!([status, proof]))?;
        Ok(output)
    }
}
