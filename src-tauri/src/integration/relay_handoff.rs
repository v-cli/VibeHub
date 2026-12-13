//! Protocol 2 Relay handoff. VR owns plans, atomic validation and recovery; Hub
//! owns short-lived approvals and the distinct human Final diff decision.
mod final_diff;

use super::{api_error, failure, success, ApiResult, AppState, ErrorCode};
use crate::{error::ApiError, services::workbench::VrPair};
use final_diff::FinalDiff;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);
const MAX_OPEN: usize = 16;
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum HandoffRequest {
    State {
        project_id: String,
        pair_id: String,
    },
    Prepare {
        project_id: String,
        pair_id: String,
    },
    Confirm {
        project_id: String,
        pair_id: String,
        confirmation_id: Uuid,
    },
    Discard {
        confirmation_id: Uuid,
    },
    ReadFinal {
        project_id: String,
        pair_id: String,
    },
    RecordFinal {
        project_id: String,
        pair_id: String,
        review_id: Uuid,
        untracked_reviewed: bool,
    },
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum HandoffReadout {
    State(Option<PendingView>),
    Prepared(Prepared),
    Pending(PendingView),
    Rejected(String),
    Discarded(bool),
    Final(FinalDiff),
    Recorded(Recorded),
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prepared {
    preview: PlanView,
    confirmation_id: Option<Uuid>,
    pending: Option<PendingView>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingView {
    plan_id: String,
    phase: Phase,
    copied: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Phase {
    NoCopy,
    ReadBack,
    Unknown,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recorded {
    plan_id: String,
    copied: usize,
    untracked: usize,
    unstaged: usize,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanView {
    plan_id: String,
    private_root: String,
    git_root: String,
    branch: Option<String>,
    operations: Vec<Operation>,
    conflicts: Vec<Issue>,
    deferred: Vec<Issue>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Operation {
    path: String,
    before: Option<FileInfo>,
    after: FileInfo,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileInfo {
    size: u64,
    mode: u32,
}
#[derive(Debug, Deserialize, Serialize)]
struct Issue {
    path: String,
    reason: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) project_id: String,
    pub(super) root: PathBuf,
    pub(super) pair: VrPair,
    directories: [(u64, u64); 3],
}
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Engine {
    pub(super) binary: PathBuf,
    fingerprint: blake3::Hash,
}
struct PlanBinding {
    target: Target,
    engine: Engine,
    plan_id: String,
    digest: blake3::Hash,
    token: String,
    copies: usize,
}
struct Approval {
    id: Uuid,
    at: Instant,
    plan: PlanBinding,
}
struct Pending {
    plan: PlanBinding,
    phase: Phase,
    final_review: Option<(Uuid, Instant, blake3::Hash)>,
}
impl Pending {
    fn view(&self) -> PendingView {
        PendingView {
            plan_id: self.plan.plan_id.clone(),
            phase: self.phase,
            copied: if self.phase == Phase::ReadBack {
                self.plan.copies
            } else {
                0
            },
        }
    }
}
#[derive(Default)]
pub(crate) struct HandoffState {
    approvals: HashMap<String, Approval>, // keyed by VR Pair ID
    pending: HashMap<String, Pending>,
}
pub(crate) type HandoffSessions = Mutex<HandoffState>;

impl AppState {
    pub async fn relay_handoff(&self, request: HandoffRequest) -> ApiResult<HandoffReadout> {
        match self.handoff(request).await {
            Ok(data) => success(data),
            Err(error) => failure(error),
        }
    }

    async fn handoff(&self, request: HandoffRequest) -> Result<HandoffReadout, ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Relay handoff currently requires Linux.",
                false,
            ));
        }
        let mut state = if matches!(&request, HandoffRequest::Discard { .. }) {
            self.handoff_sessions.lock().await
        } else {
            self.handoff_sessions
                .try_lock()
                .map_err(|_| conflict("A handoff request is still running."))?
        };
        state.approvals.retain(|_, value| value.at.elapsed() < TTL);
        match request {
            HandoffRequest::State {
                project_id,
                pair_id,
            } => Ok(HandoffReadout::State(
                state
                    .pending
                    .get(&pair_id)
                    .filter(|p| p.plan.target.project_id == project_id)
                    .map(Pending::view),
            )),
            HandoffRequest::Discard { confirmation_id } => {
                let before = state.approvals.len();
                state.approvals.retain(|_, a| a.id != confirmation_id);
                let mut discarded = before != state.approvals.len();
                for pending in state.pending.values_mut() {
                    if pending
                        .final_review
                        .as_ref()
                        .is_some_and(|(id, _, _)| *id == confirmation_id)
                    {
                        pending.final_review = None;
                        discarded = true;
                    }
                }
                Ok(HandoffReadout::Discarded(discarded))
            }
            HandoffRequest::Prepare {
                project_id,
                pair_id,
            } => {
                if state.pending.contains_key(&pair_id) {
                    return Err(conflict("Finish the pending Final diff or independently inspect the uncertain handoff before starting another."));
                }
                state.approvals.remove(&pair_id);
                if state.approvals.len() + state.pending.len() >= MAX_OPEN {
                    return Err(conflict("Too many open handoff reviews."));
                }
                let (preview, plan) = self.prepare_handoff(&project_id, &pair_id).await?;
                let mut result = Prepared {
                    preview,
                    confirmation_id: None,
                    pending: None,
                };
                if !result.preview.conflicts.is_empty() {
                    return Ok(HandoffReadout::Prepared(result));
                }
                if plan.copies == 0 {
                    let pending = Pending {
                        plan,
                        phase: Phase::NoCopy,
                        final_review: None,
                    };
                    result.pending = Some(pending.view());
                    state.pending.insert(pair_id, pending);
                } else {
                    let id = Uuid::new_v4();
                    result.confirmation_id = Some(id);
                    state.approvals.insert(
                        pair_id,
                        Approval {
                            id,
                            at: Instant::now(),
                            plan,
                        },
                    );
                }
                Ok(HandoffReadout::Prepared(result))
            }
            HandoffRequest::Confirm {
                project_id,
                pair_id,
                confirmation_id,
            } => {
                if !state.approvals.get(&pair_id).is_some_and(|a| {
                    a.id == confirmation_id && a.plan.target.project_id == project_id
                }) {
                    return Ok(HandoffReadout::Rejected("Approval expired, was discarded or targets another project. No copy attempted.".into()));
                }
                let Approval { plan, at, .. } = state
                    .approvals
                    .remove(&pair_id)
                    .expect("checked under lock");
                if let Err(error) = self.revalidate_handoff(&plan).await {
                    return Ok(HandoffReadout::Rejected(error.message));
                }
                if at.elapsed() >= TTL {
                    return Ok(HandoffReadout::Rejected(
                        "Approval expired during validation. No copy attempted.".into(),
                    ));
                }
                let outcome = self
                    .call_handoff(
                        &plan.engine,
                        &[
                            "sync",
                            "apply",
                            &plan.plan_id,
                            "--yes",
                            &format!("--expected-review={}", plan.token),
                        ],
                    )
                    .await;
                if let Err(err) = &outcome {
                    if matches!(
                        err.code,
                        ErrorCode::Conflict
                            | ErrorCode::InvalidArgument
                            | ErrorCode::NotFound
                            | ErrorCode::SecurityBlocked
                    ) {
                        return Ok(HandoffReadout::Rejected(err.message.clone()));
                    }
                }
                let mut pending = Pending {
                    plan,
                    phase: Phase::Unknown,
                    final_review: None,
                };
                // Even if apply returned an error, a committed exact journal can independently settle it.
                if self.handoff_readback(&pending.plan).await.is_ok() {
                    pending.phase = Phase::ReadBack;
                }
                let view = pending.view();
                state.pending.insert(pair_id, pending);
                Ok(HandoffReadout::Pending(view))
            }
            HandoffRequest::ReadFinal {
                project_id,
                pair_id,
            } => {
                let pending = pending_for(&mut state, &project_id, &pair_id)?;
                pending.final_review = None;
                self.check_handoff_target(&pending.plan).await?;
                if pending.phase == Phase::Unknown {
                    self.handoff_readback(&pending.plan).await.map_err(|_| conflict("The approved copy could not be read back. Inspect the VR operation and any pending recovery; Relay will not retry it."))?;
                    pending.phase = Phase::ReadBack;
                }
                let mut diff = self.read_final_diff(&pending.plan).await?;
                pending.plan.target.check_directories()?;
                diff.copied = pending.view().copied;
                if diff.complete() {
                    let id = Uuid::new_v4();
                    pending.final_review = Some((id, Instant::now(), diff.digest()));
                    diff.review_id = Some(id);
                }
                Ok(HandoffReadout::Final(diff))
            }
            HandoffRequest::RecordFinal {
                project_id,
                pair_id,
                review_id,
                untracked_reviewed,
            } => {
                let pending = pending_for(&mut state, &project_id, &pair_id)?;
                if pending
                    .final_review
                    .as_ref()
                    .is_some_and(|(id, _, _)| *id != review_id)
                {
                    return Err(conflict(
                        "Final diff review is no longer valid. Read it again.",
                    ));
                }
                let (_, at, digest) = pending.final_review.take().ok_or_else(|| {
                    conflict("Final diff review is no longer valid. Read it again.")
                })?;
                if at.elapsed() >= TTL {
                    return Err(conflict("Final diff review expired. Read it again."));
                }
                self.check_handoff_target(&pending.plan).await?;
                let diff = self.read_final_diff(&pending.plan).await?;
                pending.plan.target.check_directories()?;
                if at.elapsed() >= TTL || !diff.complete() || diff.digest() != digest {
                    return Err(conflict("Working tree or index changed, or the diff is incomplete. Read Final diff again."));
                }
                let view = pending.view();
                let (unstaged, untracked) = diff.counts();
                if untracked > 0 && !untracked_reviewed {
                    return Err(conflict(
                        "Review the untracked paths separately before recording Final diff.",
                    ));
                }
                state.pending.remove(&pair_id);
                Ok(HandoffReadout::Recorded(Recorded {
                    plan_id: view.plan_id,
                    copied: view.copied,
                    untracked,
                    unstaged,
                }))
            }
        }
    }

    // Shared selection check for Relay's reviewed VR writes.
    pub(super) async fn handoff_target(
        &self,
        project_id: &str,
        pair_id: &str,
    ) -> Result<Target, ApiError> {
        if Uuid::parse_str(pair_id).is_err() {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "Select a matched VR Pair.",
                false,
            ));
        }
        let root = self.relay_project_root(project_id)?;
        let pair = self.relay_selected_pair(project_id, pair_id).await?;
        if root != self.relay_project_root(project_id)? {
            return Err(conflict("Registered project directory changed."));
        }
        let directories = directory_stamps(&root, &pair)?;
        Ok(Target {
            directories,
            project_id: project_id.into(),
            root,
            pair,
        })
    }

    async fn prepare_handoff(
        &self,
        project_id: &str,
        pair_id: &str,
    ) -> Result<(PlanView, PlanBinding), ApiError> {
        let target = self.handoff_target(project_id, pair_id).await?;
        let engine = self.handoff_engine().await?;
        self.handoff_capabilities(&engine).await?;
        // The saved plan changes only VR review metadata. It does not copy files.
        let response = self
            .call_handoff(
                &engine,
                &["sync", "plan", pair_id, "--direction", "private-to-git"],
            )
            .await?;
        if response["saved"] != true {
            return Err(invalid());
        }
        let preview = plan_view(&target, &response["plan"])?;
        let shown = self
            .call_handoff(&engine, &["sync", "show", &preview.plan_id])
            .await?;
        if shown["plan"] != response["plan"] {
            return Err(conflict("Saved plan changed. Prepare another review."));
        }
        let token = shown["reviewToken"]
            .as_str()
            .filter(|v| is_digest(v))
            .ok_or_else(invalid)?;
        let binding = PlanBinding {
            target,
            engine,
            plan_id: preview.plan_id.clone(),
            digest: digest(&shown["plan"])?,
            token: token.into(),
            copies: preview.operations.len(),
        };
        self.check_handoff_target(&binding).await?;
        Ok((preview, binding))
    }

    async fn revalidate_handoff(&self, plan: &PlanBinding) -> Result<(), ApiError> {
        self.check_handoff_target(plan).await?;
        self.handoff_capabilities(&plan.engine).await?;
        let shown = self
            .call_handoff(&plan.engine, &["sync", "show", &plan.plan_id])
            .await?;
        if digest(&shown["plan"])? != plan.digest
            || shown["reviewToken"] != plan.token
            || plan.copies == 0
        {
            return Err(conflict("Saved plan changed. No copy attempted."));
        }
        if self.relay_project_root(&plan.target.project_id)? != plan.target.root {
            return Err(conflict(
                "Registered project directory changed. No copy attempted.",
            ));
        }
        Ok(())
    }

    async fn check_handoff_target(&self, plan: &PlanBinding) -> Result<(), ApiError> {
        let current = self
            .handoff_target(&plan.target.project_id, &plan.target.pair.id)
            .await?;
        let engine = self.handoff_engine().await?;
        if current != plan.target
            || engine.binary != plan.engine.binary
            || engine.fingerprint != plan.engine.fingerprint
        {
            return Err(conflict(
                "Project, Pair or approved VR executable changed. Do not reuse this review.",
            ));
        }
        Ok(())
    }

    async fn handoff_readback(&self, plan: &PlanBinding) -> Result<(), ApiError> {
        let result = self
            .call_handoff(&plan.engine, &["sync", "inspect", &plan.plan_id])
            .await?;
        let journal = &result["journal"];
        if journal["phase"] != "committed"
            || journal["started"].as_u64() != Some(plan.copies as u64)
            || digest(&journal["plan"])? != plan.digest
        {
            return Err(invalid());
        }
        // Read the live worktree, not only the VR operation receipt.
        self.call_handoff(&plan.engine, &["git", "status", &plan.target.pair.id])
            .await
            .and_then(|value| final_diff::check_status(&plan.target.pair.id, &value).map(|_| ()))
    }

    pub(super) async fn handoff_engine(&self) -> Result<Engine, ApiError> {
        Engine::fingerprint(self.relay_vr_binary()?)
            .await
            .ok_or_else(invalid)
    }

    pub(super) async fn reviewed_gh_engine(&self) -> Result<Engine, ApiError> {
        const MESSAGE: &str = "A healthy approved native GitHub CLI is required. Review CLI Tools.";
        let unavailable = || api_error(ErrorCode::SecurityBlocked, MESSAGE, false);
        let gh = self.healthy_tool_executable("gh", MESSAGE)?;
        if !gh.is_file()
            || gh.to_str().is_none()
            || std::fs::canonicalize(&gh).ok().as_deref() != Some(gh.as_path())
        {
            return Err(unavailable());
        }
        Engine::fingerprint(gh).await.ok_or_else(unavailable)
    }

    async fn handoff_capabilities(&self, engine: &Engine) -> Result<(), ApiError> {
        let caps = self.call_handoff(engine, &["capabilities"]).await?;
        for (name, read_only) in [
            ("sync.plan", false),
            ("sync.show", true),
            ("sync.apply", false),
            ("sync.inspect", true),
            ("git.status", true),
            ("git.diff", true),
        ] {
            let mut matching = caps["commands"]
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .filter(|op| op["name"] == name);
            let available = matching.next().is_some_and(|op| {
                op["readOnly"] == read_only
                    && op["requiresNetwork"] == false
                    && match name {
                        "sync.apply" => {
                            op["argumentsSchema"]["properties"]["expectedReview"]["type"]
                                == "string"
                        }
                        "git.diff" => op["worktreeReviewHash"] == true,
                        _ => true,
                    }
            });
            if !available || matching.next().is_some() {
                return Err(api_error(ErrorCode::ProtocolMismatch,"Installed VR lacks an offline reviewed handoff or Final diff capability. No copy attempted.",false));
            }
        }
        Ok(())
    }

    pub(super) async fn call_handoff(
        &self,
        engine: &Engine,
        argv: &[&str],
    ) -> Result<Value, ApiError> {
        if self.relay_vr_binary()? != engine.binary {
            return Err(conflict("Approved VR path changed."));
        }
        let args: Vec<OsString> = argv.iter().copied().map(Into::into).collect();
        self.run_vr2(&engine.binary, &args, &Uuid::new_v4().to_string())
            .await
            .map_err(|mut error| {
                error.message = crate::security::redact::redact(&error.message);
                error.retryable = false;
                error
            })
    }
}

impl Engine {
    pub(super) async fn fingerprint(binary: PathBuf) -> Option<Self> {
        tauri::async_runtime::spawn_blocking(move || {
            let file = std::fs::File::open(&binary).ok()?;
            let len = file.metadata().ok()?.len();
            const MAX: u64 = 256 * 1024 * 1024;
            if len == 0 || len > MAX {
                return None;
            }
            let mut hasher = blake3::Hasher::new();
            let mut bytes = file.take(MAX + 1);
            hasher.update_reader(&mut bytes).ok()?;
            if bytes.limit() != MAX + 1 - len {
                return None;
            }
            Some(Self {
                binary,
                fingerprint: hasher.finalize(),
            })
        })
        .await
        .ok()?
    }
}
impl Target {
    pub(super) fn check_directories(&self) -> Result<(), ApiError> {
        if directory_stamps(&self.root, &self.pair)? != self.directories {
            return Err(conflict(
                "A reviewed project or Git directory was replaced.",
            ));
        }
        Ok(())
    }
}
#[cfg(unix)]
fn directory_stamps(root: &Path, pair: &VrPair) -> Result<[(u64, u64); 3], ApiError> {
    use std::os::unix::fs::MetadataExt;
    let git = Path::new(&pair.git_root);
    let stamp = |path: &Path| -> Result<_, ApiError> {
        let info = std::fs::symlink_metadata(path)
            .ok()
            .filter(|m| m.is_dir())
            .ok_or_else(|| conflict("A reviewed project or Git directory is unavailable."))?;
        Ok((info.dev(), info.ino()))
    };
    Ok([stamp(root)?, stamp(git)?, stamp(&git.join(".git"))?])
}
#[cfg(not(unix))]
fn directory_stamps(_root: &Path, _pair: &VrPair) -> Result<[(u64, u64); 3], ApiError> {
    Err(conflict(
        "Reviewed directory identity is unavailable on this platform.",
    ))
}

fn pending_for<'a>(
    state: &'a mut HandoffState,
    project: &str,
    pair: &str,
) -> Result<&'a mut Pending, ApiError> {
    state
        .pending
        .get_mut(pair)
        .filter(|p| p.plan.target.project_id == project)
        .ok_or_else(|| conflict("No pending handoff for the selected project and Pair."))
}
fn conflict(message: &str) -> ApiError {
    api_error(ErrorCode::Conflict, message, false)
}
fn invalid() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VR did not return a valid reviewed handoff report.",
        false,
    )
}
fn digest(value: &Value) -> Result<blake3::Hash, ApiError> {
    serde_json::to_vec(value)
        .map(|bytes| blake3::hash(&bytes))
        .map_err(|_| invalid())
}
fn is_digest(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|c| c.is_ascii_hexdigit())
}
fn relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !Path::new(path).is_absolute()
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|p| !matches!(p, "" | "." | ".." | ".git"))
}
fn plan_view(target: &Target, plan: &Value) -> Result<PlanView, ApiError> {
    let id = plan["id"]
        .as_str()
        .filter(|id| Uuid::parse_str(id).is_ok())
        .ok_or_else(invalid)?;
    let pair: &Value = &plan["pair"];
    if plan["schemaVersion"] != 1
        || plan["direction"] != "private-to-git"
        || pair["id"] != target.pair.id
        || pair["privateRoot"] != target.pair.private_root
        || pair["gitRoot"] != target.pair.git_root
        || pair["profileId"] != target.pair.profile_id
        || plan["profile"]["id"] != target.pair.profile_id
    {
        return Err(invalid());
    }
    let branch = serde_json::from_value(plan["git"].get("branch").ok_or_else(invalid)?.clone())
        .map_err(|_| invalid())?;
    let mut seen = HashSet::new();
    let operations = plan["operations"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|op| {
            let item: Operation = serde_json::from_value(op.clone()).map_err(|_| invalid())?;
            if op["source"] != "private"
                || !relative(&item.path)
                || !seen.insert(item.path.clone())
                || op.get("before").is_none()
            {
                return Err(invalid());
            }
            Ok(item)
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    let issues = |field: &str| -> Result<Vec<Issue>, ApiError> {
        let rows: Vec<Issue> =
            serde_json::from_value(plan[field].clone()).map_err(|_| invalid())?;
        if rows.iter().any(|row| {
            !relative(&row.path)
                || row.reason.is_empty()
                || row.reason.len() > 128
                || row.reason.chars().any(char::is_control)
        }) {
            return Err(invalid());
        }
        Ok(rows)
    };
    let mut conflicts = issues("conflicts")?;
    let mut deferred = Vec::new();
    for row in issues("deferred")? {
        if row.reason.contains("delet") {
            conflicts.push(row);
        } else {
            deferred.push(row);
        }
    }
    Ok(PlanView {
        plan_id: id.into(),
        private_root: target.pair.private_root.clone(),
        git_root: target.pair.git_root.clone(),
        branch,
        operations,
        conflicts,
        deferred,
    })
}
