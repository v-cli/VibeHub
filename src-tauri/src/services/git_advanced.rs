//! Auditable Git commit, branch, and multi-remote publishing workflows.
//!
//! This service intentionally excludes rebase, hard reset, arbitrary refspecs, and plain force
//! push. Every write is represented by a structured plan and revalidated immediately before use.

use crate::error::{ApiError, ErrorCode};
use crate::repositories::{GitIdentity, RemoteBinding, SigningMethod};
use crate::security::redact::{redact, redact_command};
use crate::security::sensitive::{ContentScanner, DefaultSensitiveScanner, SensitiveFinding};
use crate::services::git_network::{
    GitNetworkOperation, GitNetworkPreview, GitNetworkResult, GitNetworkService,
};
use crate::services::process_runner::{ProcessOutput, ProcessRequest, ProcessRunner, StreamMode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const OUTPUT_LIMIT: usize = 2 * 1024 * 1024;
const MAX_COMMIT_MESSAGE_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitChangeArea {
    Staged,
    Unstaged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDiffPreview {
    pub path: String,
    pub area: GitChangeArea,
    pub patch: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitWorkingTreeStatus {
    pub staged_paths: Vec<String>,
    pub unstaged_paths: Vec<String>,
    pub conflict_paths: Vec<String>,
    pub current_branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitIdentitySummary {
    pub author_name: String,
    pub author_email: String,
    pub signing_method: SigningMethod,
    pub signing_reference_configured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitiveCommitFinding {
    pub path: String,
    pub finding: SensitiveFinding,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitPlan {
    pub repository: PathBuf,
    pub stage_paths: Vec<String>,
    pub unstage_paths: Vec<String>,
    pub final_staged_paths: Vec<String>,
    pub message: String,
    pub identity_id: String,
    pub identity: CommitIdentitySummary,
    pub sensitive_findings: Vec<SensitiveCommitFinding>,
    pub command_preview: String,
    pub plan_hash: String,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitResult {
    pub oid: String,
    pub short_oid: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitBranch {
    pub name: String,
    pub current: bool,
    pub upstream: Option<String>,
    pub ahead: u64,
    pub behind: u64,
    pub merged_into_head: bool,
    pub oid: String,
    pub subject: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchOperation {
    Create,
    Switch,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchPlan {
    pub repository: PathBuf,
    pub operation: BranchOperation,
    pub branch: String,
    pub start_point: Option<String>,
    pub current_branch: Option<String>,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub untracked_count: usize,
    pub conflict_paths: Vec<String>,
    pub merged_into_head: Option<bool>,
    pub force_delete: bool,
    pub command_preview: String,
    pub warnings: Vec<String>,
    pub plan_hash: String,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePublishMode {
    Sequential,
    Parallel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePublishTarget {
    pub binding: RemoteBinding,
    pub identity: GitIdentity,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiRemotePublishPlan {
    pub repository: PathBuf,
    pub mode: RemotePublishMode,
    pub remotes: Vec<GitNetworkPreview>,
    pub plan_hash: String,
    pub requires_confirmation: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePublishOutcome {
    pub remote: String,
    pub identity_id: String,
    pub branch: String,
    pub status: RemotePublishStatus,
    pub result: Option<GitNetworkResult>,
    pub error: Option<ApiError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePublishStatus {
    Succeeded,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiRemotePublishResult {
    pub outcomes: Vec<RemotePublishOutcome>,
    pub succeeded: usize,
    pub failed: usize,
    pub retry_remote_names: Vec<String>,
    pub partial_failure: bool,
    pub rollback_attempted: bool,
}

pub struct GitAdvancedService<'a> {
    runner: &'a dyn ProcessRunner,
    git_executable: PathBuf,
}

impl<'a> GitAdvancedService<'a> {
    pub fn new(runner: &'a dyn ProcessRunner, git_executable: impl Into<PathBuf>) -> Self {
        Self {
            runner,
            git_executable: git_executable.into(),
        }
    }

    pub async fn working_tree_status(
        &self,
        repository: &Path,
    ) -> Result<GitWorkingTreeStatus, ApiError> {
        let staged_paths = self
            .name_only(repository, true)
            .await?
            .into_iter()
            .collect();
        let unstaged_paths = self
            .name_only(repository, false)
            .await?
            .into_iter()
            .collect();
        let (_, _, _, conflict_paths) = self.status_counts(repository).await?;
        Ok(GitWorkingTreeStatus {
            staged_paths,
            unstaged_paths,
            conflict_paths,
            current_branch: self.current_branch(repository).await?,
        })
    }

    pub async fn diff(
        &self,
        repository: &Path,
        path: &str,
        area: GitChangeArea,
    ) -> Result<GitDiffPreview, ApiError> {
        validate_relative_path(path)?;
        let mut args = vec!["diff", "--no-ext-diff", "--no-color"];
        if area == GitChangeArea::Staged {
            args.push("--cached");
        }
        args.extend(["--", path]);
        let output = self.git(repository, &args, Duration::from_secs(30)).await?;
        ensure_success(&output, "Git diff failed.")?;
        Ok(GitDiffPreview {
            path: path.to_owned(),
            area,
            patch: redact(&String::from_utf8_lossy(&output.stdout)),
            truncated: output.truncated,
        })
    }

    pub async fn preview_commit(
        &self,
        repository: &Path,
        identity: &GitIdentity,
        stage_paths: Vec<String>,
        unstage_paths: Vec<String>,
        message: &str,
    ) -> Result<CommitPlan, ApiError> {
        validate_commit_message(message)?;
        let identity_summary = commit_identity(identity)?;
        let staged = self.name_only(repository, true).await?;
        let unstaged = self.name_only(repository, false).await?;
        validate_selections(&stage_paths, &unstage_paths, &staged, &unstaged)?;
        let stage = normalize_paths(stage_paths)?;
        let unstage = normalize_paths(unstage_paths)?;
        let mut final_staged = staged.into_iter().collect::<BTreeSet<_>>();
        for path in &stage {
            final_staged.insert(path.clone());
        }
        for path in &unstage {
            final_staged.remove(path);
        }
        if final_staged.is_empty() {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "At least one file must remain staged for commit.",
                false,
            ));
        }
        let final_staged_paths = final_staged.into_iter().collect::<Vec<_>>();
        let sensitive_findings = scan_sensitive_paths(repository, &final_staged_paths)?;
        let args = commit_args(identity);
        let command_preview = redact_command(
            &self.git_executable,
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
        );
        let mut plan = CommitPlan {
            repository: repository.to_path_buf(),
            stage_paths: stage,
            unstage_paths: unstage,
            final_staged_paths,
            message: message.to_owned(),
            identity_id: identity.id.clone(),
            identity: identity_summary,
            sensitive_findings,
            command_preview,
            plan_hash: String::new(),
            requires_confirmation: true,
        };
        plan.plan_hash = hash_serializable(&plan)?;
        Ok(plan)
    }

    pub async fn commit(
        &self,
        plan: &CommitPlan,
        identity: &GitIdentity,
        confirmation_hash: &str,
    ) -> Result<CommitResult, ApiError> {
        verify_hash(plan, confirmation_hash)?;
        if identity.id != plan.identity_id || commit_identity(identity)? != plan.identity {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Commit identity changed after preview.",
                false,
            ));
        }
        validate_commit_message(&plan.message)?;
        for path in &plan.stage_paths {
            self.git_ok(&plan.repository, &["add", "--", path]).await?;
        }
        for path in &plan.unstage_paths {
            self.git_ok(&plan.repository, &["restore", "--staged", "--", path])
                .await?;
        }
        let actual = self
            .name_only(&plan.repository, true)
            .await?
            .into_iter()
            .collect::<Vec<_>>();
        if actual != plan.final_staged_paths {
            return Err(api_error(
                ErrorCode::Conflict,
                "Staged files changed after commit preview.",
                false,
            ));
        }
        let findings = self
            .scan_staged_sensitive(&plan.repository, &actual)
            .await?;
        if !findings.is_empty() {
            return Err(ApiError {
                code: ErrorCode::SecurityBlocked,
                message: "Sensitive files or credential-like content block the commit.".to_owned(),
                retryable: false,
                details: Some(BTreeMap::from([(
                    "paths".to_owned(),
                    Value::Array(
                        findings
                            .iter()
                            .map(|f| Value::String(f.path.clone()))
                            .collect(),
                    ),
                )])),
            });
        }
        let args = commit_args(identity);
        let expected = redact_command(
            &self.git_executable,
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
        );
        if expected != plan.command_preview {
            return Err(api_error(
                ErrorCode::Conflict,
                "Commit command changed after preview.",
                false,
            ));
        }
        let mut owned = args.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        owned.extend(["-m".to_owned(), plan.message.clone()]);
        let refs = owned.iter().map(String::as_str).collect::<Vec<_>>();
        self.git_ok(&plan.repository, &refs).await?;
        self.read_head(&plan.repository).await
    }

    pub async fn branches(&self, repository: &Path) -> Result<Vec<GitBranch>, ApiError> {
        let format = "%(refname:short)%1f%(HEAD)%1f%(upstream:short)%1f%(upstream:track)%1f%(objectname)%1f%(subject)";
        let output = self
            .git(
                repository,
                &[
                    "for-each-ref",
                    "--sort=refname",
                    &format!("--format={format}"),
                    "refs/heads",
                ],
                Duration::from_secs(30),
            )
            .await?;
        ensure_success(&output, "Branch listing failed.")?;
        parse_branches(
            &String::from_utf8_lossy(&output.stdout),
            &self.merged_names(repository).await?,
        )
    }

    pub async fn preview_branch(
        &self,
        repository: &Path,
        operation: BranchOperation,
        branch: &str,
        start_point: Option<&str>,
    ) -> Result<BranchPlan, ApiError> {
        validate_ref(branch)?;
        if let Some(start) = start_point {
            validate_ref(start)?;
        }
        let status = self.status_counts(repository).await?;
        let branches = self.branches(repository).await?;
        let existing = branches.iter().find(|item| item.name == branch);
        match operation {
            BranchOperation::Create if existing.is_some() => {
                return Err(api_error(
                    ErrorCode::Conflict,
                    "Branch already exists.",
                    false,
                ))
            }
            BranchOperation::Switch | BranchOperation::Delete if existing.is_none() => {
                return Err(api_error(
                    ErrorCode::NotFound,
                    "Branch was not found.",
                    false,
                ))
            }
            _ => {}
        }
        if operation == BranchOperation::Delete && existing.is_some_and(|item| item.current) {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "The current branch cannot be deleted.",
                false,
            ));
        }
        let merged = existing.map(|item| item.merged_into_head);
        let force_delete = operation == BranchOperation::Delete && merged == Some(false);
        let args = branch_args(operation, branch, start_point, force_delete);
        let mut warnings = Vec::new();
        if matches!(operation, BranchOperation::Switch) && status.0 + status.1 + status.2 > 0 {
            warnings.push("Uncommitted changes may prevent switching; Git will not be allowed to overwrite them.".to_owned());
        }
        if force_delete {
            warnings.push("This branch is not merged into HEAD. Deletion is destructive and requires typed confirmation.".to_owned());
        }
        if !status.3.is_empty() {
            warnings.push(
                "Repository has unresolved conflicts; branch switching is blocked.".to_owned(),
            );
        }
        let command_preview = redact_command(
            &self.git_executable,
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
        );
        let mut plan = BranchPlan {
            repository: repository.to_path_buf(),
            operation,
            branch: branch.to_owned(),
            start_point: start_point.map(str::to_owned),
            current_branch: self.current_branch(repository).await?,
            staged_count: status.0,
            unstaged_count: status.1,
            untracked_count: status.2,
            conflict_paths: status.3,
            merged_into_head: merged,
            force_delete,
            command_preview,
            warnings,
            plan_hash: String::new(),
            requires_confirmation: operation != BranchOperation::Switch
                || status.0 + status.1 + status.2 > 0,
        };
        plan.plan_hash = hash_serializable(&plan)?;
        Ok(plan)
    }

    pub async fn apply_branch(
        &self,
        plan: &BranchPlan,
        confirmation_hash: &str,
        destructive_confirmed: bool,
    ) -> Result<Vec<GitBranch>, ApiError> {
        verify_hash(plan, confirmation_hash)?;
        if !plan.conflict_paths.is_empty() && plan.operation == BranchOperation::Switch {
            return Err(api_error(
                ErrorCode::Conflict,
                "Resolve repository conflicts before switching branches.",
                false,
            ));
        }
        if plan.force_delete && !destructive_confirmed {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Deleting an unmerged branch requires destructive confirmation.",
                false,
            ));
        }
        let args = branch_args(
            plan.operation,
            &plan.branch,
            plan.start_point.as_deref(),
            plan.force_delete,
        );
        let expected = redact_command(
            &self.git_executable,
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
        );
        if expected != plan.command_preview {
            return Err(api_error(
                ErrorCode::Conflict,
                "Branch command changed after preview.",
                false,
            ));
        }
        let output = self
            .git(&plan.repository, &args, Duration::from_secs(30))
            .await?;
        if output.exit_code != Some(0) {
            return Err(map_branch_failure(&output.stderr));
        }
        self.branches(&plan.repository).await
    }

    pub async fn preview_publish(
        &self,
        repository: &Path,
        mode: RemotePublishMode,
        targets: &[RemotePublishTarget],
    ) -> Result<MultiRemotePublishPlan, ApiError> {
        if targets.is_empty() {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "At least one remote is required.",
                false,
            ));
        }
        let mut names = BTreeSet::new();
        let network = GitNetworkService::new(self.runner, self.git_executable.clone());
        let mut remotes = Vec::new();
        for target in targets {
            if !names.insert(target.binding.name.clone()) {
                return Err(api_error(
                    ErrorCode::InvalidArgument,
                    "Remote names must be unique in a publish plan.",
                    false,
                ));
            }
            remotes.push(
                network
                    .preview(
                        repository,
                        &target.binding,
                        &target.identity,
                        GitNetworkOperation::Push,
                        target.branch.as_deref(),
                        false,
                    )
                    .await?,
            );
        }
        let warnings = vec![
            "Successful remotes are never rolled back when another remote fails.".to_owned(),
            if mode == RemotePublishMode::Parallel {
                "Parallel publishing can complete in a different order than displayed."
            } else {
                "Sequential publishing stops neither retries nor already successful remotes."
            }
            .to_owned(),
        ];
        let mut plan = MultiRemotePublishPlan {
            repository: repository.to_path_buf(),
            mode,
            remotes,
            plan_hash: String::new(),
            requires_confirmation: true,
            warnings,
        };
        plan.plan_hash = hash_serializable(&plan)?;
        Ok(plan)
    }

    pub async fn publish(
        &self,
        plan: &MultiRemotePublishPlan,
        identities: &[GitIdentity],
        confirmation_hash: &str,
    ) -> Result<MultiRemotePublishResult, ApiError> {
        verify_hash(plan, confirmation_hash)?;
        let identity_map = identities
            .iter()
            .map(|id| (id.id.as_str(), id))
            .collect::<BTreeMap<_, _>>();
        let network = GitNetworkService::new(self.runner, self.git_executable.clone());
        let outcomes = match plan.mode {
            RemotePublishMode::Sequential => {
                let mut rows = Vec::new();
                for preview in &plan.remotes {
                    rows.push(execute_publish_target(&network, preview, &identity_map).await);
                }
                rows
            }
            RemotePublishMode::Parallel => {
                // Basic production path currently preserves per-remote partial success
                // with deterministic execution. True concurrency can be restored once
                // the process futures carry a Send bound across Tauri commands.
                let mut rows = Vec::new();
                for preview in &plan.remotes {
                    rows.push(execute_publish_target(&network, preview, &identity_map).await);
                }
                rows
            }
        };
        Ok(summarize_publish(outcomes))
    }

    async fn git_ok(&self, repository: &Path, args: &[&str]) -> Result<ProcessOutput, ApiError> {
        let output = self.git(repository, args, Duration::from_secs(60)).await?;
        ensure_success(&output, "Git write operation failed.")?;
        Ok(output)
    }

    async fn git(
        &self,
        repository: &Path,
        args: &[&str],
        timeout: Duration,
    ) -> Result<ProcessOutput, ApiError> {
        let mut request = ProcessRequest::new(self.git_executable.clone(), Uuid::new_v4());
        request.args = args.iter().map(OsString::from).collect();
        request.cwd = Some(repository.to_path_buf());
        request.timeout = timeout;
        request.stdout_limit = OUTPUT_LIMIT;
        request.stderr_limit = OUTPUT_LIMIT;
        request.line_limit = 256 * 1024;
        request.stream_mode = StreamMode::RawText;
        request
            .env_allowlist
            .insert("GIT_TERMINAL_PROMPT".into(), "0".into());
        self.runner.run(request, None).await.map_err(|failure| {
            api_error(
                failure.code,
                redact(&failure.message),
                failure.code == ErrorCode::ProcessTimeout,
            )
        })
    }

    async fn name_only(
        &self,
        repository: &Path,
        cached: bool,
    ) -> Result<BTreeSet<String>, ApiError> {
        let mut args = vec!["diff", "--name-only", "--diff-filter=ACDMRTUXB"];
        if cached {
            args.push("--cached");
        }
        let output = self.git(repository, &args, Duration::from_secs(30)).await?;
        ensure_success(&output, "Git file selection failed.")?;
        let mut paths = parse_path_lines(&output.stdout)?;
        if !cached {
            let untracked = self
                .git(
                    repository,
                    &["ls-files", "--others", "--exclude-standard"],
                    Duration::from_secs(30),
                )
                .await?;
            ensure_success(&untracked, "Untracked file selection failed.")?;
            paths.extend(parse_path_lines(&untracked.stdout)?);
        }
        Ok(paths)
    }

    async fn scan_staged_sensitive(
        &self,
        repository: &Path,
        paths: &[String],
    ) -> Result<Vec<SensitiveCommitFinding>, ApiError> {
        let scanner = DefaultSensitiveScanner::default();
        let mut findings = Vec::new();
        for path in paths {
            if let Some(finding) = scanner.scan_path(path) {
                findings.push(SensitiveCommitFinding {
                    path: path.clone(),
                    finding,
                });
                continue;
            }
            let object = format!(":{path}");
            let output = self
                .git(repository, &["show", &object], Duration::from_secs(30))
                .await?;
            // A staged deletion has no index blob to scan; its removed content cannot enter the commit.
            if output.exit_code != Some(0) {
                continue;
            }
            let mut content = std::io::Cursor::new(output.stdout);
            if let Some(finding) = scanner
                .scan(&mut content, 4 * 1024 * 1024)
                .map_err(|_| {
                    api_error(
                        ErrorCode::IoError,
                        "Staged content could not be scanned.",
                        false,
                    )
                })?
                .finding
            {
                findings.push(SensitiveCommitFinding {
                    path: path.clone(),
                    finding,
                });
            }
        }
        Ok(findings)
    }

    async fn status_counts(
        &self,
        repository: &Path,
    ) -> Result<(usize, usize, usize, Vec<String>), ApiError> {
        let output = self
            .git(
                repository,
                &["status", "--porcelain=v1", "--untracked-files=all"],
                Duration::from_secs(30),
            )
            .await?;
        ensure_success(&output, "Git status failed.")?;
        parse_status_counts(&String::from_utf8_lossy(&output.stdout))
    }

    async fn current_branch(&self, repository: &Path) -> Result<Option<String>, ApiError> {
        let output = self
            .git(
                repository,
                &["symbolic-ref", "--quiet", "--short", "HEAD"],
                Duration::from_secs(30),
            )
            .await?;
        Ok((output.exit_code == Some(0))
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
    }

    async fn merged_names(&self, repository: &Path) -> Result<BTreeSet<String>, ApiError> {
        let output = self
            .git(
                repository,
                &["branch", "--format=%(refname:short)", "--merged", "HEAD"],
                Duration::from_secs(30),
            )
            .await?;
        ensure_success(&output, "Merged branch check failed.")?;
        parse_path_lines(&output.stdout)
    }

    async fn read_head(&self, repository: &Path) -> Result<CommitResult, ApiError> {
        let output = self
            .git(
                repository,
                &["log", "-1", "--format=%H%x1f%h%x1f%s"],
                Duration::from_secs(30),
            )
            .await?;
        ensure_success(&output, "Committed revision could not be read.")?;
        let text = String::from_utf8_lossy(&output.stdout);
        let fields = text.trim().split('\x1f').collect::<Vec<_>>();
        if fields.len() != 3 {
            return Err(api_error(
                ErrorCode::MalformedOutput,
                "Git returned an invalid commit record.",
                false,
            ));
        }
        Ok(CommitResult {
            oid: fields[0].to_owned(),
            short_oid: fields[1].to_owned(),
            subject: redact(fields[2]),
        })
    }
}

fn commit_identity(identity: &GitIdentity) -> Result<CommitIdentitySummary, ApiError> {
    let author_name = identity.commit_author_name.clone().ok_or_else(|| {
        api_error(
            ErrorCode::InvalidArgument,
            "Commit author name is required.",
            false,
        )
    })?;
    let author_email = identity.commit_author_email.clone().ok_or_else(|| {
        api_error(
            ErrorCode::InvalidArgument,
            "Commit author email is required.",
            false,
        )
    })?;
    if identity.signing_method != SigningMethod::None && identity.signing_key_reference.is_none() {
        return Err(api_error(
            ErrorCode::SecurityBlocked,
            "Signing is enabled but no signing identity reference is configured.",
            false,
        ));
    }
    Ok(CommitIdentitySummary {
        author_name,
        author_email,
        signing_method: identity.signing_method,
        signing_reference_configured: identity.signing_key_reference.is_some(),
    })
}

fn commit_args(identity: &GitIdentity) -> Vec<&'static str> {
    if identity.signing_method == SigningMethod::None {
        vec!["commit", "--no-gpg-sign"]
    } else {
        vec!["commit", "-S"]
    }
}

fn branch_args<'a>(
    operation: BranchOperation,
    branch: &'a str,
    start: Option<&'a str>,
    force: bool,
) -> Vec<&'a str> {
    match (operation, start, force) {
        (BranchOperation::Create, Some(start), _) => vec!["branch", branch, start],
        (BranchOperation::Create, None, _) => vec!["branch", branch],
        (BranchOperation::Switch, _, _) => vec!["switch", branch],
        (BranchOperation::Delete, _, true) => vec!["branch", "-D", branch],
        (BranchOperation::Delete, _, false) => vec!["branch", "-d", branch],
    }
}

fn validate_commit_message(message: &str) -> Result<(), ApiError> {
    let value = message.trim();
    if value.is_empty() || message.len() > MAX_COMMIT_MESSAGE_BYTES || message.contains('\0') {
        Err(api_error(
            ErrorCode::InvalidArgument,
            "Commit message is empty or too large.",
            false,
        ))
    } else {
        Ok(())
    }
}

fn validate_selections(
    stage: &[String],
    unstage: &[String],
    staged: &BTreeSet<String>,
    unstaged: &BTreeSet<String>,
) -> Result<(), ApiError> {
    let both = stage.iter().any(|path| unstage.contains(path));
    if both
        || stage.iter().any(|path| !unstaged.contains(path))
        || unstage.iter().any(|path| !staged.contains(path))
    {
        Err(api_error(
            ErrorCode::Conflict,
            "File selection no longer matches staged and unstaged changes.",
            false,
        ))
    } else {
        Ok(())
    }
}

fn normalize_paths(paths: Vec<String>) -> Result<Vec<String>, ApiError> {
    let mut result = BTreeSet::new();
    for path in paths {
        validate_relative_path(&path)?;
        result.insert(path);
    }
    Ok(result.into_iter().collect())
}

fn validate_relative_path(path: &str) -> Result<(), ApiError> {
    let value = Path::new(path);
    if path.is_empty()
        || path.contains(['\n', '\r', '\0'])
        || value.is_absolute()
        || value.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        Err(api_error(
            ErrorCode::InvalidArgument,
            "Git path must be a safe repository-relative path.",
            false,
        ))
    } else {
        Ok(())
    }
}

fn validate_ref(value: &str) -> Result<(), ApiError> {
    let valid = !value.is_empty()
        && !value.starts_with('-')
        && !value.contains("..")
        && !value.contains("@{")
        && !value.ends_with(['.', '/'])
        && !value.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        });
    if valid {
        Ok(())
    } else {
        Err(api_error(
            ErrorCode::InvalidArgument,
            "Git branch name is invalid.",
            false,
        ))
    }
}

fn scan_sensitive_paths(
    repository: &Path,
    paths: &[String],
) -> Result<Vec<SensitiveCommitFinding>, ApiError> {
    let scanner = DefaultSensitiveScanner::default();
    let mut findings = Vec::new();
    for path in paths {
        if let Some(finding) = scanner.scan_path(path) {
            findings.push(SensitiveCommitFinding {
                path: path.clone(),
                finding,
            });
            continue;
        }
        let full = repository.join(path);
        if full.is_file() {
            let mut file = std::fs::File::open(&full).map_err(|_| {
                api_error(
                    ErrorCode::IoError,
                    "A staged file could not be scanned.",
                    false,
                )
            })?;
            if let Some(finding) = scanner
                .scan(&mut file, 4 * 1024 * 1024)
                .map_err(|_| {
                    api_error(
                        ErrorCode::IoError,
                        "A staged file could not be scanned.",
                        false,
                    )
                })?
                .finding
            {
                findings.push(SensitiveCommitFinding {
                    path: path.clone(),
                    finding,
                });
            }
        }
    }
    Ok(findings)
}

fn parse_path_lines(bytes: &[u8]) -> Result<BTreeSet<String>, ApiError> {
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| {
        api_error(
            ErrorCode::MalformedOutput,
            "Git paths were not UTF-8.",
            false,
        )
    })?;
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            validate_relative_path(line)?;
            Ok(line.to_owned())
        })
        .collect()
}

fn parse_status_counts(text: &str) -> Result<(usize, usize, usize, Vec<String>), ApiError> {
    let mut staged = 0;
    let mut unstaged = 0;
    let mut untracked = 0;
    let mut conflicts = Vec::new();
    for line in text.lines() {
        if line.len() < 3 {
            continue;
        }
        let bytes = line.as_bytes();
        let path = line[3..].split(" -> ").last().unwrap_or("").to_owned();
        if bytes[0] == b'?' && bytes[1] == b'?' {
            untracked += 1;
            continue;
        }
        if matches!(
            (bytes[0], bytes[1]),
            (b'D', b'D')
                | (b'A', b'U')
                | (b'U', b'D')
                | (b'U', b'A')
                | (b'D', b'U')
                | (b'A', b'A')
                | (b'U', b'U')
        ) {
            conflicts.push(path);
            continue;
        }
        if bytes[0] != b' ' {
            staged += 1;
        }
        if bytes[1] != b' ' {
            unstaged += 1;
        }
    }
    Ok((staged, unstaged, untracked, conflicts))
}

fn parse_branches(text: &str, merged: &BTreeSet<String>) -> Result<Vec<GitBranch>, ApiError> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let fields = line.split('\x1f').collect::<Vec<_>>();
            if fields.len() != 6 {
                return Err(api_error(
                    ErrorCode::MalformedOutput,
                    "Git branch output was malformed.",
                    false,
                ));
            }
            let (ahead, behind) = parse_track(fields[3]);
            Ok(GitBranch {
                name: fields[0].to_owned(),
                current: fields[1] == "*",
                upstream: (!fields[2].is_empty()).then(|| fields[2].to_owned()),
                ahead,
                behind,
                merged_into_head: merged.contains(fields[0]),
                oid: fields[4].to_owned(),
                subject: redact(fields[5]),
            })
        })
        .collect()
}

fn parse_track(value: &str) -> (u64, u64) {
    let digits = value
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect::<Vec<u64>>();
    let ahead = if value.contains("ahead") {
        digits.first().copied().unwrap_or(0)
    } else {
        0
    };
    let behind = if value.contains("behind") {
        digits.last().copied().unwrap_or(0)
    } else {
        0
    };
    (ahead, behind)
}

fn map_branch_failure(stderr: &[u8]) -> ApiError {
    let safe = redact(&String::from_utf8_lossy(stderr));
    let lower = safe.to_ascii_lowercase();
    let (code, message) =
        if lower.contains("would be overwritten") || lower.contains("resolve your current index") {
            (
                ErrorCode::Conflict,
                "Uncommitted changes or conflicts prevent the branch operation.",
            )
        } else if lower.contains("not fully merged") {
            (
                ErrorCode::SecurityBlocked,
                "The branch is not fully merged.",
            )
        } else {
            (ErrorCode::IoError, "Git branch operation failed.")
        };
    ApiError {
        code,
        message: message.to_owned(),
        retryable: false,
        details: (!safe.trim().is_empty())
            .then(|| BTreeMap::from([("diagnostic".to_owned(), Value::String(safe))])),
    }
}

fn ensure_success(output: &ProcessOutput, message: &str) -> Result<(), ApiError> {
    if output.exit_code == Some(0) {
        Ok(())
    } else {
        Err(ApiError {
            code: ErrorCode::IoError,
            message: message.to_owned(),
            retryable: false,
            details: Some(BTreeMap::from([(
                "diagnostic".to_owned(),
                Value::String(redact(&String::from_utf8_lossy(&output.stderr))),
            )])),
        })
    }
}

fn hash_serializable<T: Serialize>(value: &T) -> Result<String, ApiError> {
    let bytes = serde_json::to_vec(value).map_err(|_| {
        api_error(
            ErrorCode::InternalError,
            "Plan could not be serialized.",
            false,
        )
    })?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

fn verify_hash<T: Serialize>(plan: &T, confirmation_hash: &str) -> Result<(), ApiError> {
    let value = serde_json::to_value(plan).map_err(|_| {
        api_error(
            ErrorCode::InternalError,
            "Plan could not be verified.",
            false,
        )
    })?;
    let mut value = value;
    if let Some(object) = value.as_object_mut() {
        object.insert("planHash".to_owned(), Value::String(String::new()));
    }
    let expected = hash_serializable(&value)?;
    if expected == confirmation_hash {
        Ok(())
    } else {
        Err(api_error(
            ErrorCode::Conflict,
            "Confirmation does not match the reviewed plan.",
            false,
        ))
    }
}

async fn execute_publish_target(
    network: &GitNetworkService<'_>,
    preview: &GitNetworkPreview,
    identities: &BTreeMap<&str, &GitIdentity>,
) -> RemotePublishOutcome {
    match identities.get(preview.auth_identity_id.as_str()).copied() {
        Some(identity) => match network.execute(preview, identity, true, false).await {
            Ok(result) => RemotePublishOutcome {
                remote: preview.remote.clone(),
                identity_id: preview.auth_identity_id.clone(),
                branch: preview.branch.clone(),
                status: RemotePublishStatus::Succeeded,
                result: Some(result),
                error: None,
            },
            Err(error) => RemotePublishOutcome {
                remote: preview.remote.clone(),
                identity_id: preview.auth_identity_id.clone(),
                branch: preview.branch.clone(),
                status: RemotePublishStatus::Failed,
                result: None,
                error: Some(error),
            },
        },
        None => RemotePublishOutcome {
            remote: preview.remote.clone(),
            identity_id: preview.auth_identity_id.clone(),
            branch: preview.branch.clone(),
            status: RemotePublishStatus::Failed,
            result: None,
            error: Some(api_error(
                ErrorCode::AuthRequired,
                "The remote identity is unavailable.",
                false,
            )),
        },
    }
}

fn summarize_publish(outcomes: Vec<RemotePublishOutcome>) -> MultiRemotePublishResult {
    let succeeded = outcomes
        .iter()
        .filter(|row| row.status == RemotePublishStatus::Succeeded)
        .count();
    let failed = outcomes
        .iter()
        .filter(|row| row.status == RemotePublishStatus::Failed)
        .count();
    let retry_remote_names = outcomes
        .iter()
        .filter(|row| row.status == RemotePublishStatus::Failed)
        .map(|row| row.remote.clone())
        .collect();
    MultiRemotePublishResult {
        partial_failure: succeeded > 0 && failed > 0,
        outcomes,
        succeeded,
        failed,
        retry_remote_names,
        rollback_attempted: false,
    }
}

fn api_error(code: ErrorCode, message: impl Into<String>, retryable: bool) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable,
        details: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_and_signing_identities_are_separate() {
        let identity = GitIdentity {
            id: "work".into(),
            name: "Work auth".into(),
            provider: "github".into(),
            host: "github.com".into(),
            username: Some("work".into()),
            email: None,
            auth_method: crate::repositories::GitAuthMethod::Ssh,
            credential_reference: None,
            ssh_host_alias: Some("github-work".into()),
            commit_author_name: Some("Alice".into()),
            commit_author_email: Some("alice@example.com".into()),
            signing_method: SigningMethod::Ssh,
            signing_key_reference: Some("signing:work".into()),
            created_at: String::new(),
            updated_at: String::new(),
        };
        let summary = commit_identity(&identity).unwrap();
        assert_eq!(summary.author_email, "alice@example.com");
        assert!(summary.signing_reference_configured);
        assert_eq!(commit_args(&identity), vec!["commit", "-S"]);
    }

    #[test]
    fn sensitive_files_and_unsafe_paths_are_blocked() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("normal.txt"),
            "Authorization: Bearer abcdefghijklmnopqrstuvwxyz",
        )
        .unwrap();
        let findings =
            scan_sensitive_paths(dir.path(), &["normal.txt".into(), ".env".into()]).unwrap();
        assert_eq!(findings.len(), 2);
        assert_eq!(
            validate_relative_path("../secret"),
            Err(api_error(
                ErrorCode::InvalidArgument,
                "Git path must be a safe repository-relative path.",
                false
            ))
        );
    }

    #[test]
    fn unmerged_delete_and_branch_conflicts_are_high_risk() {
        assert_eq!(
            branch_args(BranchOperation::Delete, "topic", None, true),
            vec!["branch", "-D", "topic"]
        );
        assert_eq!(
            map_branch_failure(b"error: branch is not fully merged").code,
            ErrorCode::SecurityBlocked
        );
        assert_eq!(
            map_branch_failure(b"local changes would be overwritten").code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn multi_remote_partial_failure_is_explicit_and_retryable_per_remote() {
        let outcomes = vec![
            RemotePublishOutcome {
                remote: "origin".into(),
                identity_id: "personal".into(),
                branch: "main".into(),
                status: RemotePublishStatus::Succeeded,
                result: None,
                error: None,
            },
            RemotePublishOutcome {
                remote: "work".into(),
                identity_id: "work".into(),
                branch: "release".into(),
                status: RemotePublishStatus::Failed,
                result: None,
                error: Some(api_error(
                    ErrorCode::AuthRequired,
                    "Authentication required",
                    false,
                )),
            },
        ];
        let result = summarize_publish(outcomes);
        assert!(result.partial_failure);
        assert_eq!(result.retry_remote_names, vec!["work"]);
        assert!(!result.rollback_attempted);
    }

    #[test]
    fn status_parser_exposes_conflicts_and_uncommitted_changes() {
        let status =
            parse_status_counts("M  staged.txt\n M changed.txt\n?? new.txt\nUU conflict.txt\n")
                .unwrap();
        assert_eq!((status.0, status.1, status.2), (1, 1, 1));
        assert_eq!(status.3, vec!["conflict.txt"]);
    }
}
