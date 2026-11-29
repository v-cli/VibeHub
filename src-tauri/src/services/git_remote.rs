//! Read-only Git status, remote inspection/planning, and repository diagnostics.
//!
//! This service never performs fetch, pull, push, or writes Git configuration. Remote CRUD
//! operations are represented as reviewable plans for a later apply task.

use crate::error::{ApiError, ErrorCode};
use crate::repositories::{GitIdentity, RemoteBinding};
use crate::security::redact::redact;
use crate::services::process_runner::{ProcessRequest, ProcessRunner, StreamMode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const GIT_OUTPUT_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileChange {
    pub path: String,
    pub original_path: Option<String>,
    pub index_status: String,
    pub worktree_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitSummary {
    pub oid: String,
    pub short_oid: String,
    pub subject: String,
    pub author_name: String,
    pub author_email: String,
    pub authored_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub repository_root: PathBuf,
    pub branch: Option<String>,
    pub detached_head: bool,
    pub head_oid: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u64,
    pub behind: u64,
    pub staged: Vec<GitFileChange>,
    pub unstaged: Vec<GitFileChange>,
    pub untracked: Vec<GitFileChange>,
    pub conflicted: Vec<GitFileChange>,
    pub clean: bool,
    pub last_commit: Option<GitCommitSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteProviderKind {
    Github,
    Gitlab,
    Gitea,
    SelfHosted,
    LocalBare,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProviderMetadata {
    pub kind: RemoteProviderKind,
    pub host: Option<String>,
    pub owner: Option<String>,
    pub repository: Option<String>,
    pub local_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRemote {
    pub name: String,
    /// Actual remote name in this repository. `name` may be a composite GUI key.
    pub remote_name: String,
    pub repository: PathBuf,
    pub repository_name: String,
    /// Display/persistence-safe URL. Embedded HTTP credentials are always removed.
    pub url: String,
    pub push_url: Option<String>,
    pub default_branch: Option<String>,
    pub provider: RemoteProviderMetadata,
    pub identity: Option<RemoteIdentitySummary>,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteIdentitySummary {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub host: String,
    pub auth_method: String,
    pub commit_author_name: Option<String>,
    pub commit_author_email: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePlanOperation {
    Add,
    Update,
    Remove,
    SetDefault,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteChangePlan {
    pub operation: RemotePlanOperation,
    pub remote_name: String,
    pub command_preview: String,
    pub before: Option<GitRemote>,
    pub after: Option<GitRemote>,
    pub warnings: Vec<String>,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticStatus {
    Pass,
    Warning,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticCheck {
    pub id: String,
    pub status: DiagnosticStatus,
    pub summary: String,
    pub error_code: Option<ErrorCode>,
    /// A review-only suggestion. It is never automatically executed.
    pub suggested_plan: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDoctorReport {
    pub repository: PathBuf,
    pub checks: Vec<DiagnosticCheck>,
}

pub struct GitRemoteService<'a> {
    runner: &'a dyn ProcessRunner,
    git_executable: PathBuf,
}

impl<'a> GitRemoteService<'a> {
    pub fn new(runner: &'a dyn ProcessRunner, git_executable: impl Into<PathBuf>) -> Self {
        Self {
            runner,
            git_executable: git_executable.into(),
        }
    }

    pub async fn status(&self, repository: &Path) -> Result<GitStatus, ApiError> {
        let root_output = self
            .git(repository, &["rev-parse", "--show-toplevel"])
            .await?;
        let root = text(&root_output.stdout)?;
        let repository_root = PathBuf::from(root.trim());

        let status_output = self
            .git(
                &repository_root,
                &[
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "--untracked-files=all",
                ],
            )
            .await?;
        let mut status = parse_porcelain_v2(&repository_root, &text(&status_output.stdout)?)?;

        let log_output = self
            .git_allow_failure(
                &repository_root,
                &["log", "-1", "--format=%H%x1f%h%x1f%s%x1f%an%x1f%ae%x1f%aI"],
            )
            .await?;
        if log_output.exit_code == Some(0) {
            status.last_commit = parse_last_commit(&text(&log_output.stdout)?)?;
        }
        Ok(status)
    }

    pub async fn add_remote(
        &self,
        repository: &Path,
        name: &str,
        url: &str,
    ) -> Result<(), ApiError> {
        validate_remote_name(name)?;
        let safe_url = sanitize_remote_url(url)?;
        let output = self
            .git_allow_failure(repository, &["remote", "add", name, &safe_url])
            .await?;
        if output.exit_code == Some(0) {
            Ok(())
        } else {
            Err(map_git_failure(&output.stderr))
        }
    }

    pub async fn remotes(
        &self,
        repository: &Path,
        bindings: &[RemoteBinding],
        identities: &[GitIdentity],
    ) -> Result<Vec<GitRemote>, ApiError> {
        // `git config --get-regexp` exits with 1 when no keys match. That is a
        // valid empty remote list, not an I/O failure.
        let output = self
            .git_allow_failure(
                repository,
                &[
                    "config",
                    "--local",
                    "--get-regexp",
                    r"^remote\..*\.(url|pushurl)$",
                ],
            )
            .await?;
        let raw = match output.exit_code {
            Some(0) => text(&output.stdout)?,
            Some(1) if output.stdout.is_empty() => String::new(),
            _ => return Err(map_git_failure(&output.stderr)),
        };
        Ok(parse_remotes(&raw, bindings, identities))
    }

    pub async fn doctor(&self, repository: &Path) -> GitDoctorReport {
        let mut checks = Vec::new();
        match self.git(repository, &["rev-parse", "--git-dir"]).await {
            Ok(_) => checks.push(check(
                "git.repository",
                DiagnosticStatus::Pass,
                "Git repository metadata is readable.",
                None,
                None,
            )),
            Err(error) => checks.push(check(
                "git.repository",
                DiagnosticStatus::Fail,
                &error.message,
                Some(error.code),
                error.details.as_ref().and_then(|details| {
                    details
                        .get("suggestedPlan")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                }),
            )),
        }

        match self
            .git_allow_failure(repository, &["fsck", "--no-dangling", "--no-progress"])
            .await
        {
            Ok(output) if output.exit_code == Some(0) => checks.push(check(
                "git.integrity",
                DiagnosticStatus::Pass,
                "Git object database passed a read-only integrity check.",
                None,
                None,
            )),
            Ok(output) => checks.push(check(
                "git.integrity",
                DiagnosticStatus::Fail,
                &redact(&String::from_utf8_lossy(&output.stderr)),
                Some(ErrorCode::Conflict),
                Some(
                    "Review `git fsck` output and restore from a known-good clone or backup."
                        .to_owned(),
                ),
            )),
            Err(error) => checks.push(check(
                "git.integrity",
                DiagnosticStatus::Fail,
                &error.message,
                Some(error.code),
                None,
            )),
        }

        match self
            .git_allow_failure(repository, &["config", "--get-all", "credential.helper"])
            .await
        {
            Ok(output) if output.exit_code == Some(0) && !output.stdout.is_empty() => checks.push(check(
                "git.credential_helper",
                DiagnosticStatus::Pass,
                "A Git credential helper is configured.",
                None,
                None,
            )),
            _ => checks.push(check(
                "git.credential_helper",
                DiagnosticStatus::Warning,
                "No Git credential helper was detected.",
                Some(ErrorCode::AuthRequired),
                Some("Review a platform credential-helper configuration; do not store credentials in remote URLs.".to_owned()),
            )),
        }

        GitDoctorReport {
            repository: repository.to_path_buf(),
            checks,
        }
    }

    async fn git(
        &self,
        cwd: &Path,
        args: &[&str],
    ) -> Result<crate::services::process_runner::ProcessOutput, ApiError> {
        let output = self.git_allow_failure(cwd, args).await?;
        if output.exit_code == Some(0) {
            Ok(output)
        } else {
            Err(map_git_failure(&output.stderr))
        }
    }

    async fn git_allow_failure(
        &self,
        cwd: &Path,
        args: &[&str],
    ) -> Result<crate::services::process_runner::ProcessOutput, ApiError> {
        let mut request = ProcessRequest::new(self.git_executable.clone(), Uuid::new_v4());
        request.args = args.iter().map(OsString::from).collect();
        request.cwd = Some(cwd.to_path_buf());
        request.timeout = Duration::from_secs(30);
        request.stdout_limit = GIT_OUTPUT_LIMIT;
        request.stderr_limit = GIT_OUTPUT_LIMIT;
        request.line_limit = 256 * 1024;
        request.stream_mode = StreamMode::RawText;
        self.runner.run(request, None).await.map_err(|error| {
            api_error(
                error.code,
                error.message,
                error.code == ErrorCode::ProcessTimeout,
            )
        })
    }
}

pub fn plan_remote_add(
    name: &str,
    url: &str,
    make_default: bool,
) -> Result<RemoteChangePlan, ApiError> {
    validate_remote_name(name)?;
    let safe_url = sanitize_remote_url(url)?;
    let remote = GitRemote {
        name: name.to_owned(),
        remote_name: name.to_owned(),
        repository: PathBuf::new(),
        repository_name: String::new(),
        url: safe_url.clone(),
        push_url: None,
        default_branch: None,
        provider: provider_metadata(&safe_url),
        identity: None,
        is_default: make_default,
    };
    Ok(RemoteChangePlan {
        operation: RemotePlanOperation::Add,
        remote_name: name.to_owned(),
        command_preview: format!("git remote add {name} {safe_url}"),
        before: None,
        after: Some(remote),
        warnings: Vec::new(),
        requires_confirmation: true,
    })
}

pub fn plan_remote_update(current: &GitRemote, url: &str) -> Result<RemoteChangePlan, ApiError> {
    let safe_url = sanitize_remote_url(url)?;
    let mut after = current.clone();
    after.url = safe_url.clone();
    after.provider = provider_metadata(&safe_url);
    Ok(RemoteChangePlan {
        operation: RemotePlanOperation::Update,
        remote_name: current.name.clone(),
        command_preview: format!("git remote set-url {} {}", current.name, safe_url),
        before: Some(current.clone()),
        after: Some(after),
        warnings: Vec::new(),
        requires_confirmation: true,
    })
}

pub fn plan_remote_remove(current: &GitRemote) -> RemoteChangePlan {
    RemoteChangePlan {
        operation: RemotePlanOperation::Remove,
        remote_name: current.name.clone(),
        command_preview: format!("git remote remove {}", current.name),
        before: Some(current.clone()),
        after: None,
        warnings: if current.is_default {
            vec!["Removing the default remote requires selecting a replacement.".to_owned()]
        } else {
            Vec::new()
        },
        requires_confirmation: true,
    }
}

pub fn plan_set_default(current: &GitRemote) -> RemoteChangePlan {
    let mut after = current.clone();
    after.is_default = true;
    RemoteChangePlan {
        operation: RemotePlanOperation::SetDefault,
        remote_name: current.name.clone(),
        command_preview: format!("set project default remote to {}", current.name),
        before: Some(current.clone()),
        after: Some(after),
        warnings: Vec::new(),
        requires_confirmation: true,
    }
}

pub fn sanitize_remote_url(url: &str) -> Result<String, ApiError> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.contains(['\n', '\r', '\0']) {
        return Err(api_error(
            ErrorCode::InvalidArgument,
            "Remote URL is empty or contains control characters.",
            false,
        ));
    }
    let safe = redact(trimmed);
    if safe.contains("[REDACTED]") {
        // Preserve a usable URL while removing userinfo entirely rather than persisting a marker.
        if let Some((scheme, rest)) = trimmed.split_once("://") {
            let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let authority = &rest[..authority_end];
            if let Some(at) = authority.rfind('@') {
                return Ok(format!(
                    "{scheme}://{}{}",
                    &authority[at + 1..],
                    &rest[authority_end..]
                ));
            }
        }
    }
    Ok(safe)
}

pub fn provider_metadata(url: &str) -> RemoteProviderMetadata {
    let (host, path, local_path) = split_remote(url);
    let lower_host = host.as_deref().unwrap_or_default().to_ascii_lowercase();
    let kind = if local_path.is_some() {
        RemoteProviderKind::LocalBare
    } else if matches!(lower_host.as_str(), "github.com" | "www.github.com") {
        RemoteProviderKind::Github
    } else if matches!(lower_host.as_str(), "gitlab.com" | "www.gitlab.com") {
        RemoteProviderKind::Gitlab
    } else if lower_host.contains("gitea") {
        RemoteProviderKind::Gitea
    } else {
        RemoteProviderKind::SelfHosted
    };
    let pieces = path
        .trim_matches('/')
        .trim_end_matches(".git")
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    RemoteProviderMetadata {
        kind,
        host,
        owner: (pieces.len() >= 2).then(|| pieces[..pieces.len() - 1].join("/")),
        repository: pieces.last().map(|value| (*value).to_owned()),
        local_path,
    }
}

fn parse_porcelain_v2(root: &Path, output: &str) -> Result<GitStatus, ApiError> {
    let mut status = GitStatus {
        repository_root: root.to_path_buf(),
        branch: None,
        detached_head: false,
        head_oid: None,
        upstream: None,
        ahead: 0,
        behind: 0,
        staged: Vec::new(),
        unstaged: Vec::new(),
        untracked: Vec::new(),
        conflicted: Vec::new(),
        clean: true,
        last_commit: None,
    };
    for line in output.lines() {
        if let Some(value) = line.strip_prefix("# branch.oid ") {
            if value != "(initial)" {
                status.head_oid = Some(value.to_owned());
            }
        } else if let Some(value) = line.strip_prefix("# branch.head ") {
            status.detached_head = value == "(detached)";
            if !status.detached_head && value != "(unknown)" {
                status.branch = Some(value.to_owned());
            }
        } else if let Some(value) = line.strip_prefix("# branch.upstream ") {
            status.upstream = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("# branch.ab ") {
            for item in value.split_whitespace() {
                if let Some(ahead) = item.strip_prefix('+') {
                    status.ahead = ahead.parse().unwrap_or(0);
                } else if let Some(behind) = item.strip_prefix('-') {
                    status.behind = behind.parse().unwrap_or(0);
                }
            }
        } else if let Some(path) = line.strip_prefix("? ") {
            status.untracked.push(change(path, None, "?", "?"));
        } else if line.starts_with("u ") {
            let fields = line.splitn(11, ' ').collect::<Vec<_>>();
            if fields.len() == 11 {
                let xy = fields[1].as_bytes();
                status.conflicted.push(change(
                    fields[10],
                    None,
                    char_status(xy.first().copied()),
                    char_status(xy.get(1).copied()),
                ));
            }
        } else if line.starts_with("1 ") || line.starts_with("2 ") {
            let is_rename = line.starts_with("2 ");
            let count = if is_rename { 10 } else { 9 };
            let fields = line.splitn(count, ' ').collect::<Vec<_>>();
            if fields.len() == count {
                let xy = fields[1].as_bytes();
                let path_field = fields[count - 1];
                let (path, original) = if is_rename {
                    path_field
                        .split_once('\t')
                        .map(|(to, from)| (to, Some(from)))
                        .unwrap_or((path_field, None))
                } else {
                    (path_field, None)
                };
                let item = change(
                    path,
                    original,
                    char_status(xy.first().copied()),
                    char_status(xy.get(1).copied()),
                );
                if item.index_status != "." {
                    status.staged.push(item.clone());
                }
                if item.worktree_status != "." {
                    status.unstaged.push(item);
                }
            }
        }
    }
    status.clean = status.staged.is_empty()
        && status.unstaged.is_empty()
        && status.untracked.is_empty()
        && status.conflicted.is_empty();
    Ok(status)
}

fn parse_last_commit(output: &str) -> Result<Option<GitCommitSummary>, ApiError> {
    let line = output.trim_end_matches(['\r', '\n']);
    if line.is_empty() {
        return Ok(None);
    }
    let fields = line.split('\x1f').collect::<Vec<_>>();
    if fields.len() != 6 {
        return Err(api_error(
            ErrorCode::MalformedOutput,
            "Git log returned an unexpected record.",
            false,
        ));
    }
    Ok(Some(GitCommitSummary {
        oid: fields[0].to_owned(),
        short_oid: fields[1].to_owned(),
        subject: fields[2].to_owned(),
        author_name: fields[3].to_owned(),
        author_email: fields[4].to_owned(),
        authored_at: fields[5].to_owned(),
    }))
}

fn parse_remotes(
    raw: &str,
    bindings: &[RemoteBinding],
    identities: &[GitIdentity],
) -> Vec<GitRemote> {
    let mut urls = BTreeMap::<String, (Option<String>, Option<String>)>::new();
    for line in raw.lines() {
        let Some((key, value)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let Some(rest) = key.strip_prefix("remote.") else {
            continue;
        };
        let Some((name, field)) = rest.rsplit_once('.') else {
            continue;
        };
        let entry = urls.entry(name.to_owned()).or_default();
        match field {
            "url" => entry.0 = sanitize_remote_url(value.trim()).ok(),
            "pushurl" => entry.1 = sanitize_remote_url(value.trim()).ok(),
            _ => {}
        }
    }
    let identity_by_id = identities
        .iter()
        .map(|identity| (identity.id.as_str(), identity))
        .collect::<BTreeMap<_, _>>();
    let binding_by_name = bindings
        .iter()
        .map(|binding| (binding.name.as_str(), binding))
        .collect::<BTreeMap<_, _>>();
    urls.into_iter()
        .filter_map(|(name, (url, push_url))| {
            let url = url?;
            let binding = binding_by_name.get(name.as_str()).copied();
            let identity = binding
                .and_then(|binding| binding.git_identity_id.as_deref())
                .and_then(|id| identity_by_id.get(id).copied())
                .map(identity_summary);
            Some(GitRemote {
                default_branch: binding.and_then(|binding| binding.branch.clone()),
                is_default: binding.is_some_and(|binding| binding.is_default),
                provider: provider_metadata(&url),
                remote_name: name.clone(),
                name,
                repository: PathBuf::new(),
                repository_name: String::new(),
                url,
                push_url,
                identity,
            })
        })
        .collect()
}

fn identity_summary(identity: &GitIdentity) -> RemoteIdentitySummary {
    RemoteIdentitySummary {
        id: identity.id.clone(),
        name: identity.name.clone(),
        provider: identity.provider.clone(),
        host: identity.host.clone(),
        auth_method: identity.auth_method.to_string(),
        commit_author_name: identity.commit_author_name.clone(),
        commit_author_email: identity.commit_author_email.clone(),
    }
}

fn split_remote(url: &str) -> (Option<String>, String, Option<PathBuf>) {
    if let Some((_, rest)) = url.split_once("://") {
        if url.starts_with("file://") {
            let path = PathBuf::from(rest);
            return (None, rest.to_owned(), Some(path));
        }
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let host = authority
            .rsplit('@')
            .next()
            .unwrap_or(authority)
            .split(':')
            .next()
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        return (host, rest[authority_end..].to_owned(), None);
    }
    if let Some((authority, path)) = url.split_once(':') {
        if !authority.contains('/') && !authority.contains('\\') {
            let host = authority.rsplit('@').next().map(str::to_owned);
            return (host, path.to_owned(), None);
        }
    }
    (None, url.to_owned(), Some(PathBuf::from(url)))
}

fn map_git_failure(stderr: &[u8]) -> ApiError {
    let raw = String::from_utf8_lossy(stderr);
    let lower = raw.to_ascii_lowercase();
    if lower.contains("dubious ownership") || lower.contains("safe.directory") {
        let mut details = BTreeMap::new();
        details.insert(
            "suggestedPlan".to_owned(),
            Value::String("Review repository ownership, then optionally add this exact path to Git safe.directory.".to_owned()),
        );
        return ApiError {
            code: ErrorCode::SecurityBlocked,
            message: "Git refused the repository because its ownership is not trusted.".to_owned(),
            retryable: false,
            details: Some(details),
        };
    }
    let (code, message, retryable) = if lower.contains("not a git repository") {
        (
            ErrorCode::NotFound,
            "The path is not a Git repository.",
            false,
        )
    } else if lower.contains("remote") && lower.contains("already exists") {
        (
            ErrorCode::Conflict,
            "A remote with this name already exists in the selected repository.",
            false,
        )
    } else if lower.contains("authentication failed")
        || lower.contains("permission denied (publickey)")
    {
        (ErrorCode::AuthRequired, "Git authentication failed.", false)
    } else if lower.contains("could not resolve host") || lower.contains("failed to connect") {
        (
            ErrorCode::NetworkError,
            "Git could not reach the remote host.",
            true,
        )
    } else if lower.contains("index file corrupt") || lower.contains("bad object") {
        (
            ErrorCode::Conflict,
            "The Git repository appears to be damaged.",
            false,
        )
    } else {
        (ErrorCode::IoError, "The Git command failed.", false)
    };
    api_error(code, message, retryable)
}

fn validate_remote_name(name: &str) -> Result<(), ApiError> {
    let valid = !name.is_empty()
        && !name.starts_with('-')
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        });
    if valid {
        Ok(())
    } else {
        Err(api_error(
            ErrorCode::InvalidArgument,
            "Remote name contains unsupported characters.",
            false,
        ))
    }
}

fn change(path: &str, original: Option<&str>, index: &str, worktree: &str) -> GitFileChange {
    GitFileChange {
        path: path.to_owned(),
        original_path: original.map(str::to_owned),
        index_status: index.to_owned(),
        worktree_status: worktree.to_owned(),
    }
}

fn char_status(value: Option<u8>) -> &'static str {
    match value {
        Some(b'.') | None => ".",
        Some(b'M') => "M",
        Some(b'T') => "T",
        Some(b'A') => "A",
        Some(b'D') => "D",
        Some(b'R') => "R",
        Some(b'C') => "C",
        Some(b'U') => "U",
        Some(b'?') => "?",
        _ => "!",
    }
}

fn text(bytes: &[u8]) -> Result<String, ApiError> {
    String::from_utf8(bytes.to_vec()).map_err(|_| {
        api_error(
            ErrorCode::MalformedOutput,
            "Git output was not valid UTF-8.",
            false,
        )
    })
}

fn check(
    id: &str,
    status: DiagnosticStatus,
    summary: &str,
    error_code: Option<ErrorCode>,
    suggested_plan: Option<String>,
) -> DiagnosticCheck {
    DiagnosticCheck {
        id: id.to_owned(),
        status,
        summary: summary.to_owned(),
        error_code,
        suggested_plan,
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
    fn parses_status_matrix_and_detached_head() {
        let status = parse_porcelain_v2(
            Path::new("/repo"),
            "# branch.oid abcdef\n# branch.head (detached)\n# branch.upstream origin/main\n# branch.ab +2 -1\n1 M. N... 100644 100644 100644 abc def staged.txt\n1 .M N... 100644 100644 100644 abc def changed.txt\n? new.txt\nu UU N... 100644 100644 100644 100644 a b c conflict.txt\n",
        )
        .unwrap();
        assert!(status.detached_head);
        assert_eq!(status.ahead, 2);
        assert_eq!(status.behind, 1);
        assert_eq!(status.staged[0].path, "staged.txt");
        assert_eq!(status.unstaged[0].path, "changed.txt");
        assert_eq!(status.untracked[0].path, "new.txt");
        assert_eq!(status.conflicted[0].path, "conflict.txt");
        assert!(!status.clean);
    }

    #[test]
    fn strips_credentials_and_classifies_provider_metadata() {
        let safe = sanitize_remote_url("https://alice:secret@github.com/acme/repo.git").unwrap();
        assert_eq!(safe, "https://github.com/acme/repo.git");
        assert!(!safe.contains("secret"));
        let provider = provider_metadata(&safe);
        assert_eq!(provider.kind, RemoteProviderKind::Github);
        assert_eq!(provider.owner.as_deref(), Some("acme"));
        assert_eq!(provider.repository.as_deref(), Some("repo"));

        assert_eq!(
            provider_metadata("/srv/git/repo.git").kind,
            RemoteProviderKind::LocalBare
        );
    }

    #[test]
    fn remote_plans_are_preview_only_and_redacted() {
        let plan = plan_remote_add(
            "origin",
            "https://user:token@gitlab.example.com/team/repo.git",
            true,
        )
        .unwrap();
        assert!(!plan.command_preview.contains("token"));
        assert!(plan.requires_confirmation);
        assert_eq!(plan.operation, RemotePlanOperation::Add);
    }

    #[test]
    fn maps_safe_directory_auth_network_and_corruption_errors() {
        assert_eq!(
            map_git_failure(b"fatal: detected dubious ownership; add safe.directory").code,
            ErrorCode::SecurityBlocked
        );
        assert_eq!(
            map_git_failure(b"Permission denied (publickey)").code,
            ErrorCode::AuthRequired
        );
        assert_eq!(
            map_git_failure(b"Could not resolve host: example.com").code,
            ErrorCode::NetworkError
        );
        assert_eq!(
            map_git_failure(b"fatal: index file corrupt").code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn combines_multiple_remotes_with_separate_auth_and_commit_identity() {
        use crate::repositories::{GitAuthMethod, SigningMethod};
        let identity = GitIdentity {
            id: "work".to_owned(),
            name: "Work auth".to_owned(),
            provider: "gitlab".to_owned(),
            host: "gitlab.example.com".to_owned(),
            username: Some("alice".to_owned()),
            email: None,
            auth_method: GitAuthMethod::Ssh,
            credential_reference: None,
            ssh_host_alias: Some("gitlab-work".to_owned()),
            commit_author_name: Some("Alice Example".to_owned()),
            commit_author_email: Some("alice@example.com".to_owned()),
            signing_method: SigningMethod::None,
            signing_key_reference: None,
            created_at: "2026-08-22T00:00:00Z".to_owned(),
            updated_at: "2026-08-22T00:00:00Z".to_owned(),
        };
        let binding = RemoteBinding {
            id: "b1".to_owned(),
            project_id: "p1".to_owned(),
            name: "origin".to_owned(),
            provider: "gitlab".to_owned(),
            url: "git@gitlab-work:team/repo.git".to_owned(),
            branch: Some("main".to_owned()),
            git_identity_id: Some("work".to_owned()),
            is_default: true,
            last_fetch_at: None,
            last_push_at: None,
            created_at: "2026-08-22T00:00:00Z".to_owned(),
            updated_at: "2026-08-22T00:00:00Z".to_owned(),
        };
        let remotes = parse_remotes(
            "remote.origin.url git@gitlab-work:team/repo.git\nremote.mirror.url /srv/repo.git\n",
            &[binding],
            &[identity],
        );
        assert_eq!(remotes.len(), 2);
        let origin = remotes
            .iter()
            .find(|remote| remote.name == "origin")
            .unwrap();
        assert!(origin.is_default);
        assert_eq!(origin.default_branch.as_deref(), Some("main"));
        assert_eq!(
            origin
                .identity
                .as_ref()
                .unwrap()
                .commit_author_email
                .as_deref(),
            Some("alice@example.com")
        );
        assert_eq!(
            remotes
                .iter()
                .find(|remote| remote.name == "mirror")
                .unwrap()
                .provider
                .kind,
            RemoteProviderKind::LocalBare
        );
    }
}
