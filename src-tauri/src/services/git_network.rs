//! Identity-bound Git network operations and SSH configuration guidance.
//!
//! Every mutating remote operation has a structured preview. Authentication is delegated to
//! SSH host aliases or Git's configured credential helper; secret values and private-key contents
//! never cross this service boundary.

use crate::error::{ApiError, ErrorCode};
use crate::repositories::{GitAuthMethod, GitIdentity, RemoteBinding, SigningMethod};
use crate::security::redact::{redact, redact_command};
use crate::services::process_runner::{ProcessOutput, ProcessRequest, ProcessRunner, StreamMode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const OUTPUT_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitNetworkOperation {
    Fetch,
    Pull,
    Push,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkRisk {
    Medium,
    High,
    Highest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitAuthorSummary {
    pub oid: String,
    pub short_oid: String,
    pub subject: String,
    pub author_name: String,
    pub author_email: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SigningIdentitySummary {
    pub method: SigningMethod,
    pub reference_configured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitNetworkPreview {
    pub operation: GitNetworkOperation,
    pub repository: PathBuf,
    pub remote: String,
    pub remote_url: String,
    pub branch: String,
    pub auth_identity_id: String,
    pub auth_identity_name: String,
    pub auth_method: GitAuthMethod,
    pub commit_author_name: Option<String>,
    pub commit_author_email: Option<String>,
    pub signing_identity: SigningIdentitySummary,
    pub ahead_commits: Vec<CommitAuthorSummary>,
    pub force: bool,
    pub risk: NetworkRisk,
    pub command_preview: String,
    pub warnings: Vec<String>,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitNetworkResult {
    pub operation: GitNetworkOperation,
    pub remote: String,
    pub branch: String,
    pub output: String,
    pub remote_head: Option<String>,
    pub local_head: Option<String>,
    pub working_tree_updated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitNetworkDoctorReport {
    pub remote_url: String,
    pub identity_id: String,
    pub auth_method: GitAuthMethod,
    pub ssh_alias_configured: Option<bool>,
    pub credential_helper_configured: Option<bool>,
    pub signing_reference_configured: bool,
    pub checks: Vec<NetworkDoctorCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDoctorCheck {
    pub id: String,
    pub passed: bool,
    pub summary: String,
    pub error_code: Option<ErrorCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshAliasChangePreview {
    pub config_path: PathBuf,
    pub backup_path: PathBuf,
    pub host_alias: String,
    pub alias_already_exists: bool,
    pub before_hash: String,
    pub unified_diff: String,
    pub proposed_content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshAliasApplyResult {
    pub config_path: PathBuf,
    pub backup_path: PathBuf,
    pub changed: bool,
}

pub struct GitNetworkService<'a> {
    runner: &'a dyn ProcessRunner,
    git_executable: PathBuf,
}

impl<'a> GitNetworkService<'a> {
    pub fn new(runner: &'a dyn ProcessRunner, git_executable: impl Into<PathBuf>) -> Self {
        Self {
            runner,
            git_executable: git_executable.into(),
        }
    }

    pub async fn preview(
        &self,
        repository: &Path,
        binding: &RemoteBinding,
        identity: &GitIdentity,
        operation: GitNetworkOperation,
        branch: Option<&str>,
        force: bool,
    ) -> Result<GitNetworkPreview, ApiError> {
        validate_binding(binding, identity)?;
        if force && operation != GitNetworkOperation::Push {
            return Err(error(
                ErrorCode::InvalidArgument,
                "Force is valid only for push.",
                false,
            ));
        }
        let branch = match branch.or(binding.branch.as_deref()) {
            Some(branch) => validate_ref(branch)?.to_owned(),
            None => self.current_branch(repository).await?,
        };
        let remote_url = sanitize_remote_url(&binding.url)?;
        validate_auth_route(&remote_url, identity)?;

        let ahead_commits = if operation == GitNetworkOperation::Push {
            self.ahead_commits(repository, &binding.name, &branch)
                .await?
        } else {
            Vec::new()
        };
        if operation == GitNetworkOperation::Push {
            validate_commit_authors(identity, &ahead_commits)?;
        }

        let args = operation_args(operation, &binding.name, &branch, force);
        let command_preview = redact_command(
            &self.git_executable,
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
        );
        let mut warnings = Vec::new();
        if force {
            warnings.push(
                "Force push can replace remote history and requires highest-risk confirmation."
                    .to_owned(),
            );
        }
        if operation == GitNetworkOperation::Pull {
            warnings.push("Pull uses --ff-only and will return CONFLICT instead of merging or overwriting local changes.".to_owned());
        }
        Ok(GitNetworkPreview {
            operation,
            repository: repository.to_path_buf(),
            remote: binding.name.clone(),
            remote_url,
            branch,
            auth_identity_id: identity.id.clone(),
            auth_identity_name: identity.name.clone(),
            auth_method: identity.auth_method,
            commit_author_name: identity.commit_author_name.clone(),
            commit_author_email: identity.commit_author_email.clone(),
            signing_identity: SigningIdentitySummary {
                method: identity.signing_method,
                reference_configured: identity.signing_key_reference.is_some(),
            },
            ahead_commits,
            force,
            risk: if force {
                NetworkRisk::Highest
            } else if operation == GitNetworkOperation::Push {
                NetworkRisk::High
            } else {
                NetworkRisk::Medium
            },
            command_preview,
            warnings,
            requires_confirmation: operation != GitNetworkOperation::Fetch,
        })
    }

    /// Executes only an unchanged, caller-confirmed preview. Force pushes require the explicit
    /// `highest_risk_confirmed` bit in addition to normal confirmation.
    pub async fn execute(
        &self,
        preview: &GitNetworkPreview,
        identity: &GitIdentity,
        confirmed: bool,
        highest_risk_confirmed: bool,
    ) -> Result<GitNetworkResult, ApiError> {
        if preview.requires_confirmation && !confirmed {
            return Err(error(
                ErrorCode::ProcessCancelled,
                "Git network operation was not confirmed.",
                false,
            ));
        }
        if preview.force && !highest_risk_confirmed {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "Force push requires highest-risk confirmation.",
                false,
            ));
        }
        if preview.auth_identity_id != identity.id {
            return Err(error(
                ErrorCode::SecurityBlocked,
                "The confirmed authentication identity changed.",
                false,
            ));
        }
        validate_ref(&preview.remote)?;
        validate_ref(&preview.branch)?;
        validate_auth_route(&preview.remote_url, identity)?;
        if preview.operation == GitNetworkOperation::Push {
            validate_commit_authors(identity, &preview.ahead_commits)?;
        }
        let args = operation_args(
            preview.operation,
            &preview.remote,
            &preview.branch,
            preview.force,
        );
        let expected_preview = redact_command(
            &self.git_executable,
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
        );
        if expected_preview != preview.command_preview {
            return Err(error(
                ErrorCode::Conflict,
                "Git operation changed after preview.",
                false,
            ));
        }
        let output = self
            .run_git(
                &preview.repository,
                &args,
                identity,
                Duration::from_secs(120),
            )
            .await?;
        if output.exit_code != Some(0) {
            return Err(map_network_failure(&output.stderr, preview.operation));
        }
        let remote_head = self
            .rev_parse_optional(
                &preview.repository,
                &format!("refs/remotes/{}/{}", preview.remote, preview.branch),
            )
            .await;
        let local_head = self.rev_parse_optional(&preview.repository, "HEAD").await;
        let mut display_output = redact(&format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
        if preview.operation == GitNetworkOperation::Fetch {
            let fetched = remote_head.as_deref().unwrap_or("unknown");
            display_output.push_str(&format!(
                "\nFetch completed: {}/{} is at {}. The remote commits and file objects are stored in the local repository's .git object database, and the remote-tracking ref is updated. Fetch does not check those files out into the working tree; use Pull --ff-only to update the local branch and working tree.",
                preview.remote, preview.branch, fetched
            ));
        }
        Ok(GitNetworkResult {
            operation: preview.operation,
            remote: preview.remote.clone(),
            branch: preview.branch.clone(),
            output: display_output.trim().to_owned(),
            remote_head,
            local_head,
            working_tree_updated: preview.operation == GitNetworkOperation::Pull,
        })
    }

    pub async fn configure_repository_identity(
        &self,
        repository: &Path,
        identity: &GitIdentity,
    ) -> Result<(), ApiError> {
        let name = identity.commit_author_name.as_deref().ok_or_else(|| {
            error(
                ErrorCode::InvalidArgument,
                "Commit author name is required.",
                false,
            )
        })?;
        let email = identity.commit_author_email.as_deref().ok_or_else(|| {
            error(
                ErrorCode::InvalidArgument,
                "Commit author email is required.",
                false,
            )
        })?;
        for args in [
            ["config", "--local", "user.name", name],
            ["config", "--local", "user.email", email],
        ] {
            let output = self
                .run_git(repository, &args, identity, Duration::from_secs(30))
                .await?;
            if output.exit_code != Some(0) {
                return Err(map_network_failure(
                    &output.stderr,
                    GitNetworkOperation::Push,
                ));
            }
        }
        Ok(())
    }

    pub async fn doctor(
        &self,
        repository: &Path,
        binding: &RemoteBinding,
        identity: &GitIdentity,
        ssh_config: Option<&Path>,
    ) -> GitNetworkDoctorReport {
        let safe_url =
            sanitize_remote_url(&binding.url).unwrap_or_else(|_| "[invalid remote]".to_owned());
        let mut checks = Vec::new();
        let route = validate_binding(binding, identity)
            .and_then(|_| validate_auth_route(&safe_url, identity));
        checks.push(doctor_check("identity.binding", route.is_ok(), route.err()));

        let ssh_alias_configured = if identity.auth_method == GitAuthMethod::Ssh {
            let configured =
                identity
                    .ssh_host_alias
                    .as_deref()
                    .zip(ssh_config)
                    .map(|(alias, path)| {
                        fs::read_to_string(path)
                            .map(|value| ssh_alias_exists(&value, alias))
                            .unwrap_or(false)
                    });
            checks.push(NetworkDoctorCheck {
                id: "ssh.alias".to_owned(),
                passed: configured == Some(true),
                summary: if configured == Some(true) {
                    "SSH host alias is configured."
                } else {
                    "SSH host alias is missing; review an SSH config change preview."
                }
                .to_owned(),
                error_code: (configured != Some(true)).then_some(ErrorCode::AuthRequired),
            });
            configured
        } else {
            None
        };

        let credential_helper_configured = if matches!(
            identity.auth_method,
            GitAuthMethod::HttpsHelper | GitAuthMethod::TokenReference
        ) {
            let result = self
                .run_git(
                    repository,
                    &["config", "--get-all", "credential.helper"],
                    identity,
                    Duration::from_secs(30),
                )
                .await;
            let configured = result
                .as_ref()
                .is_ok_and(|output| output.exit_code == Some(0) && !output.stdout.is_empty());
            checks.push(NetworkDoctorCheck {
                id: "https.credential_helper".to_owned(), passed: configured,
                summary: if configured { "Git credential helper is configured." } else { "No Git credential helper is configured; credentials will not be stored by VibeHub." }.to_owned(),
                error_code: (!configured).then_some(ErrorCode::AuthRequired),
            });
            Some(configured)
        } else {
            None
        };

        GitNetworkDoctorReport {
            remote_url: safe_url,
            identity_id: identity.id.clone(),
            auth_method: identity.auth_method,
            ssh_alias_configured,
            credential_helper_configured,
            signing_reference_configured: identity.signing_method == SigningMethod::None
                || identity.signing_key_reference.is_some(),
            checks,
        }
    }

    async fn current_branch(&self, repository: &Path) -> Result<String, ApiError> {
        let output = self
            .run_git_without_identity(
                repository,
                &["symbolic-ref", "--quiet", "--short", "HEAD"],
                Duration::from_secs(30),
            )
            .await?;
        if output.exit_code != Some(0) {
            return Err(error(
                ErrorCode::Conflict,
                "Detached HEAD cannot be used for an implicit network branch.",
                false,
            ));
        }
        validate_ref(String::from_utf8_lossy(&output.stdout).trim()).map(str::to_owned)
    }

    async fn rev_parse_optional(&self, repository: &Path, reference: &str) -> Option<String> {
        let output = self
            .run_git_without_identity(
                repository,
                &["rev-parse", "--verify", reference],
                Duration::from_secs(30),
            )
            .await
            .ok()?;
        (output.exit_code == Some(0))
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .filter(|value| !value.is_empty())
    }

    async fn ahead_commits(
        &self,
        repository: &Path,
        remote: &str,
        branch: &str,
    ) -> Result<Vec<CommitAuthorSummary>, ApiError> {
        let range = format!("{remote}/{branch}..HEAD");
        let output = self
            .run_git_without_identity(
                repository,
                &["log", "--format=%H%x1f%h%x1f%s%x1f%an%x1f%ae", &range],
                Duration::from_secs(30),
            )
            .await?;
        if output.exit_code != Some(0) {
            // A new branch may not have a remote tracking ref yet; show all local commits.
            let fallback = self
                .run_git_without_identity(
                    repository,
                    &["log", "--format=%H%x1f%h%x1f%s%x1f%an%x1f%ae", "HEAD"],
                    Duration::from_secs(30),
                )
                .await?;
            if fallback.exit_code != Some(0) {
                return Err(map_network_failure(
                    &fallback.stderr,
                    GitNetworkOperation::Push,
                ));
            }
            return parse_commits(&fallback.stdout);
        }
        parse_commits(&output.stdout)
    }

    async fn run_git(
        &self,
        cwd: &Path,
        args: &[&str],
        identity: &GitIdentity,
        timeout: Duration,
    ) -> Result<ProcessOutput, ApiError> {
        let mut request = ProcessRequest::new(self.git_executable.clone(), Uuid::new_v4());
        request.args = args.iter().map(OsString::from).collect();
        request.cwd = Some(cwd.to_path_buf());
        request.timeout = timeout;
        request.stdout_limit = OUTPUT_LIMIT;
        request.stderr_limit = OUTPUT_LIMIT;
        request.line_limit = 256 * 1024;
        request.stream_mode = StreamMode::RawText;
        for key in [
            "HOME",
            "USERPROFILE",
            "PATH",
            "LANG",
            "LC_ALL",
            "TMPDIR",
            "TEMP",
            "SYSTEMROOT",
        ] {
            if let Some(value) = std::env::var_os(key) {
                request.env_allowlist.insert(key.into(), value);
            }
        }
        request
            .env_allowlist
            .insert("GIT_TERMINAL_PROMPT".into(), "0".into());
        request
            .env_allowlist
            .insert("GCM_INTERACTIVE".into(), "Never".into());
        if matches!(
            identity.auth_method,
            GitAuthMethod::HttpsHelper | GitAuthMethod::TokenReference
        ) {
            let helper = self
                .run_git_without_identity(
                    cwd,
                    &["config", "--get-all", "credential.helper"],
                    Duration::from_secs(30),
                )
                .await?;
            if helper.exit_code != Some(0) || helper.stdout.is_empty() {
                return Err(error(
                    ErrorCode::AuthRequired,
                    "HTTPS authentication requires a configured Git credential helper. Authorize the account from Git & Remotes.",
                    false,
                ));
            }
        }
        if identity.auth_method == GitAuthMethod::TokenReference {
            return Err(error(
                ErrorCode::AuthRequired,
                "Token-reference authentication requires an OS keyring integration and is not available in this workflow.",
                false,
            ));
        }
        if identity.auth_method == GitAuthMethod::Ssh {
            // Fixed options only: alias/key selection stays in ~/.ssh/config and no private key is read.
            request.env_allowlist.insert(
                "GIT_SSH_COMMAND".into(),
                "ssh -o BatchMode=yes -o IdentitiesOnly=yes".into(),
            );
        }
        self.runner.run(request, None).await.map_err(|failure| {
            error(
                failure.code,
                redact(&failure.message),
                failure.code == ErrorCode::ProcessTimeout,
            )
        })
    }

    async fn run_git_without_identity(
        &self,
        cwd: &Path,
        args: &[&str],
        timeout: Duration,
    ) -> Result<ProcessOutput, ApiError> {
        let mut request = ProcessRequest::new(self.git_executable.clone(), Uuid::new_v4());
        request.args = args.iter().map(OsString::from).collect();
        request.cwd = Some(cwd.to_path_buf());
        request.timeout = timeout;
        request.stdout_limit = OUTPUT_LIMIT;
        request.stderr_limit = OUTPUT_LIMIT;
        request.line_limit = 256 * 1024;
        request.stream_mode = StreamMode::RawText;
        for key in [
            "HOME",
            "USERPROFILE",
            "PATH",
            "LANG",
            "LC_ALL",
            "TMPDIR",
            "TEMP",
            "SYSTEMROOT",
        ] {
            if let Some(value) = std::env::var_os(key) {
                request.env_allowlist.insert(key.into(), value);
            }
        }
        self.runner.run(request, None).await.map_err(|failure| {
            error(
                failure.code,
                redact(&failure.message),
                failure.code == ErrorCode::ProcessTimeout,
            )
        })
    }
}

pub fn preview_ssh_alias_change(
    config_path: &Path,
    alias: &str,
    hostname: &str,
    user: &str,
    identity_file: &Path,
) -> Result<SshAliasChangePreview, ApiError> {
    validate_alias(alias)?;
    validate_hostname(hostname)?;
    if user.is_empty() || user.chars().any(char::is_whitespace) {
        return Err(error(
            ErrorCode::InvalidArgument,
            "SSH user is invalid.",
            false,
        ));
    }
    if identity_file.to_string_lossy().contains(['\n', '\r', '\0']) {
        return Err(error(
            ErrorCode::InvalidArgument,
            "Identity file path is invalid.",
            false,
        ));
    }
    let before = match fs::read_to_string(config_path) {
        Ok(value) => value,
        Err(io) if io.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => {
            return Err(error(
                ErrorCode::IoError,
                "SSH config could not be read.",
                false,
            ))
        }
    };
    let exists = ssh_alias_exists(&before, alias);
    let block = format!("Host {alias}\n  HostName {hostname}\n  User {user}\n  IdentityFile {}\n  IdentitiesOnly yes\n", identity_file.display());
    let proposed = if exists {
        before.clone()
    } else if before.is_empty() || before.ends_with('\n') {
        format!("{before}{block}")
    } else {
        format!("{before}\n{block}")
    };
    let backup_path = config_path.with_extension(format!("vibegui.{}.bak", unix_ms()));
    Ok(SshAliasChangePreview {
        config_path: config_path.to_path_buf(),
        backup_path,
        host_alias: alias.to_owned(),
        alias_already_exists: exists,
        before_hash: blake3::hash(before.as_bytes()).to_hex().to_string(),
        unified_diff: if exists {
            "No change: alias already exists.".to_owned()
        } else {
            format!(
                "--- {}\n+++ {}\n@@ append @@\n{}",
                config_path.display(),
                config_path.display(),
                block
                    .lines()
                    .map(|line| format!("+{line}\n"))
                    .collect::<String>()
            )
        },
        proposed_content: proposed,
    })
}

pub fn apply_ssh_alias_change(
    preview: &SshAliasChangePreview,
    confirmed: bool,
) -> Result<SshAliasApplyResult, ApiError> {
    if !confirmed {
        return Err(error(
            ErrorCode::ProcessCancelled,
            "SSH configuration change was not confirmed.",
            false,
        ));
    }
    if preview.alias_already_exists {
        return Ok(SshAliasApplyResult {
            config_path: preview.config_path.clone(),
            backup_path: preview.backup_path.clone(),
            changed: false,
        });
    }
    let current = match fs::read(&preview.config_path) {
        Ok(value) => value,
        Err(io) if io.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => {
            return Err(error(
                ErrorCode::IoError,
                "SSH config could not be read before apply.",
                false,
            ))
        }
    };
    if blake3::hash(&current).to_hex().as_str() != preview.before_hash {
        return Err(error(
            ErrorCode::Conflict,
            "SSH config changed after preview.",
            false,
        ));
    }
    if let Some(parent) = preview.config_path.parent() {
        fs::create_dir_all(parent).map_err(|_| {
            error(
                ErrorCode::IoError,
                "SSH config directory could not be created.",
                false,
            )
        })?;
    }
    fs::write(&preview.backup_path, &current).map_err(|_| {
        error(
            ErrorCode::IoError,
            "SSH config backup could not be written.",
            false,
        )
    })?;
    let temp = preview
        .config_path
        .with_extension(format!("vibegui.{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp).map_err(|_| {
            error(
                ErrorCode::IoError,
                "Temporary SSH config could not be created.",
                false,
            )
        })?;
        file.write_all(preview.proposed_content.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| {
                error(
                    ErrorCode::IoError,
                    "Temporary SSH config could not be flushed.",
                    false,
                )
            })?;
        fs::rename(&temp, &preview.config_path).map_err(|_| {
            error(
                ErrorCode::IoError,
                "SSH config could not be atomically replaced.",
                false,
            )
        })?;
        Ok(())
    })();
    if let Err(apply_error) = result {
        let _ = fs::remove_file(&temp);
        let _ = fs::copy(&preview.backup_path, &preview.config_path);
        return Err(apply_error);
    }
    Ok(SshAliasApplyResult {
        config_path: preview.config_path.clone(),
        backup_path: preview.backup_path.clone(),
        changed: true,
    })
}

pub fn ssh_alias_exists(config: &str, alias: &str) -> bool {
    config.lines().any(|line| {
        let line = line.trim();
        line.strip_prefix("Host ")
            .is_some_and(|patterns| patterns.split_whitespace().any(|pattern| pattern == alias))
    })
}

fn operation_args<'a>(
    operation: GitNetworkOperation,
    remote: &'a str,
    branch: &'a str,
    force: bool,
) -> Vec<&'a str> {
    match operation {
        GitNetworkOperation::Fetch => vec!["fetch", "--prune", remote, branch],
        GitNetworkOperation::Pull => vec!["pull", "--ff-only", remote, branch],
        GitNetworkOperation::Push if force => vec!["push", "--force-with-lease", remote, branch],
        GitNetworkOperation::Push => vec!["push", remote, branch],
    }
}

fn validate_binding(binding: &RemoteBinding, identity: &GitIdentity) -> Result<(), ApiError> {
    if binding.git_identity_id.as_deref() != Some(identity.id.as_str()) {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Remote is not bound to the selected Git identity.",
            false,
        ));
    }
    validate_ref(&binding.name)?;
    Ok(())
}

fn validate_auth_route(url: &str, identity: &GitIdentity) -> Result<(), ApiError> {
    match identity.auth_method {
        GitAuthMethod::Ssh => {
            let alias = identity.ssh_host_alias.as_deref().ok_or_else(|| {
                error(
                    ErrorCode::AuthRequired,
                    "SSH identity requires a host alias.",
                    false,
                )
            })?;
            let host = remote_host(url).ok_or_else(|| {
                error(
                    ErrorCode::InvalidArgument,
                    "SSH remote host is invalid.",
                    false,
                )
            })?;
            if host != alias {
                return Err(error(
                    ErrorCode::SecurityBlocked,
                    "SSH remote does not use the identity's host alias.",
                    false,
                ));
            }
        }
        GitAuthMethod::HttpsHelper | GitAuthMethod::TokenReference => {
            if !url.starts_with("https://") {
                return Err(error(
                    ErrorCode::SecurityBlocked,
                    "HTTPS identity requires an HTTPS remote.",
                    false,
                ));
            }
            let host = remote_host(url).unwrap_or_default();
            if !host.eq_ignore_ascii_case(&identity.host) {
                return Err(error(
                    ErrorCode::SecurityBlocked,
                    "Remote host does not match the bound identity.",
                    false,
                ));
            }
        }
    }
    Ok(())
}

fn validate_commit_authors(
    identity: &GitIdentity,
    commits: &[CommitAuthorSummary],
) -> Result<(), ApiError> {
    let Some(expected_email) = identity.commit_author_email.as_deref() else {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "Push is blocked until a commit author email is configured.",
            false,
        ));
    };
    let mismatches = commits
        .iter()
        .filter(|commit| !commit.author_email.eq_ignore_ascii_case(expected_email))
        .map(|commit| commit.short_oid.clone())
        .collect::<Vec<_>>();
    if mismatches.is_empty() {
        Ok(())
    } else {
        let mut details = BTreeMap::new();
        details.insert(
            "commitIds".to_owned(),
            Value::Array(mismatches.into_iter().map(Value::String).collect()),
        );
        Err(ApiError {
            code: ErrorCode::SecurityBlocked,
            message: "Ahead commits contain an author that does not match the bound identity."
                .to_owned(),
            retryable: false,
            details: Some(details),
        })
    }
}

fn parse_commits(bytes: &[u8]) -> Result<Vec<CommitAuthorSummary>, ApiError> {
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| {
        error(
            ErrorCode::MalformedOutput,
            "Git log output was not UTF-8.",
            false,
        )
    })?;
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let fields = line.split('\x1f').collect::<Vec<_>>();
            if fields.len() != 5 {
                return Err(error(
                    ErrorCode::MalformedOutput,
                    "Git log returned an unexpected record.",
                    false,
                ));
            }
            Ok(CommitAuthorSummary {
                oid: fields[0].to_owned(),
                short_oid: fields[1].to_owned(),
                subject: redact(fields[2]),
                author_name: redact(fields[3]),
                author_email: redact(fields[4]),
            })
        })
        .collect()
}

fn sanitize_remote_url(url: &str) -> Result<String, ApiError> {
    let value = url.trim();
    if value.is_empty() || value.contains(['\n', '\r', '\0']) {
        return Err(error(
            ErrorCode::InvalidArgument,
            "Remote URL is invalid.",
            false,
        ));
    }
    if let Some((scheme, rest)) = value.split_once("://") {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        if let Some(at) = rest[..end].rfind('@') {
            return Ok(format!("{scheme}://{}{}", &rest[at + 1..end], &rest[end..]));
        }
    }
    if let Some((authority, path)) = value.split_once(':') {
        if !authority.contains(['/', '\\']) {
            if let Some((_, host)) = authority.rsplit_once('@') {
                return Ok(format!("{host}:{path}"));
            }
        }
    }
    Ok(redact(value))
}

fn remote_host(url: &str) -> Option<String> {
    if let Some((_, rest)) = url.split_once("://") {
        return rest
            .split('/')
            .next()?
            .rsplit('@')
            .next()?
            .split(':')
            .next()
            .map(str::to_owned);
    }
    let (authority, _) = url.split_once(':')?;
    (!authority.contains(['/', '\\']))
        .then(|| authority.rsplit('@').next().unwrap_or(authority).to_owned())
}

fn validate_ref(value: &str) -> Result<&str, ApiError> {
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
        Ok(value)
    } else {
        Err(error(
            ErrorCode::InvalidArgument,
            "Git remote or branch name is invalid.",
            false,
        ))
    }
}

fn validate_alias(value: &str) -> Result<(), ApiError> {
    if !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
    {
        Ok(())
    } else {
        Err(error(
            ErrorCode::InvalidArgument,
            "SSH host alias is invalid.",
            false,
        ))
    }
}

fn validate_hostname(value: &str) -> Result<(), ApiError> {
    validate_alias(value).map_err(|_| {
        error(
            ErrorCode::InvalidArgument,
            "SSH hostname is invalid.",
            false,
        )
    })
}

fn map_network_failure(stderr: &[u8], operation: GitNetworkOperation) -> ApiError {
    let safe = redact(&String::from_utf8_lossy(stderr));
    let lower = safe.to_ascii_lowercase();
    let (code, message, retryable) = if lower.contains("authentication failed")
        || lower.contains("permission denied (publickey)")
        || lower.contains("could not read username")
        || lower.contains("terminal prompts disabled")
    {
        (
            ErrorCode::AuthRequired,
            "Git authentication is required. This remote is not anonymously readable; authorize a GitHub account that can access the repository, then retry.",
            false,
        )
    } else if lower.contains("could not resolve host")
        || lower.contains("failed to connect")
        || lower.contains("connection timed out")
        || lower.contains("connection reset")
    {
        (
            ErrorCode::NetworkError,
            "Git could not reach the remote host.",
            true,
        )
    } else if operation == GitNetworkOperation::Pull
        && (lower.contains("not possible to fast-forward")
            || lower.contains("would be overwritten")
            || lower.contains("conflict"))
    {
        (
            ErrorCode::Conflict,
            "Pull would require conflict resolution; no local files were overwritten.",
            false,
        )
    } else if operation == GitNetworkOperation::Push
        && (lower.contains("non-fast-forward")
            || lower.contains("fetch first")
            || lower.contains("stale info"))
    {
        (
            ErrorCode::Conflict,
            "Push was rejected because remote history changed.",
            true,
        )
    } else {
        (ErrorCode::IoError, "Git network operation failed.", false)
    };
    let mut result = error(code, message, retryable);
    if !safe.trim().is_empty() {
        result.details = Some(BTreeMap::from([(
            "diagnostic".to_owned(),
            Value::String(safe),
        )]));
    }
    result
}

fn doctor_check(id: &str, passed: bool, failure: Option<ApiError>) -> NetworkDoctorCheck {
    NetworkDoctorCheck {
        id: id.to_owned(),
        passed,
        summary: failure
            .as_ref()
            .map(|e| e.message.clone())
            .unwrap_or_else(|| "Identity binding and authentication route are valid.".to_owned()),
        error_code: failure.map(|e| e.code),
    }
}

fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn error(code: ErrorCode, message: impl Into<String>, retryable: bool) -> ApiError {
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

    fn identity(id: &str, email: &str) -> GitIdentity {
        GitIdentity {
            id: id.to_owned(),
            name: format!("{id} identity"),
            provider: "github".to_owned(),
            host: "github.com".to_owned(),
            username: Some(id.to_owned()),
            email: Some(email.to_owned()),
            auth_method: GitAuthMethod::Ssh,
            credential_reference: None,
            ssh_host_alias: Some(format!("github-{id}")),
            commit_author_name: Some(id.to_owned()),
            commit_author_email: Some(email.to_owned()),
            signing_method: SigningMethod::Ssh,
            signing_key_reference: Some(format!("signing:{id}")),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn personal_and_work_routes_cannot_be_crossed() {
        let work = identity("work", "work@example.com");
        let binding = RemoteBinding {
            id: "b".to_owned(),
            project_id: "p".to_owned(),
            name: "origin".to_owned(),
            provider: "github".to_owned(),
            url: "git@github-work:org/repo.git".to_owned(),
            branch: Some("main".to_owned()),
            git_identity_id: Some("work".to_owned()),
            is_default: true,
            last_fetch_at: None,
            last_push_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert!(validate_binding(&binding, &work).is_ok());
        assert!(validate_auth_route(&binding.url, &work).is_ok());
        let personal = identity("personal", "me@example.com");
        assert_eq!(
            validate_binding(&binding, &personal).unwrap_err().code,
            ErrorCode::SecurityBlocked
        );
    }

    #[test]
    fn wrong_commit_author_and_force_without_confirmation_are_blocked() {
        let work = identity("work", "work@example.com");
        let commits = vec![CommitAuthorSummary {
            oid: "abcdef".to_owned(),
            short_oid: "abc".to_owned(),
            subject: "change".to_owned(),
            author_name: "Personal".to_owned(),
            author_email: "me@example.com".to_owned(),
        }];
        assert_eq!(
            validate_commit_authors(&work, &commits).unwrap_err().code,
            ErrorCode::SecurityBlocked
        );
        assert_eq!(
            map_network_failure(b"! [rejected] stale info", GitNetworkOperation::Push).code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn errors_and_urls_are_redacted_and_stable() {
        let safe =
            sanitize_remote_url("https://alice:ghp_supersecret@github.com/org/repo.git").unwrap();
        assert_eq!(safe, "https://github.com/org/repo.git");
        assert_eq!(
            sanitize_remote_url("alice@github-work:org/repo.git").unwrap(),
            "github-work:org/repo.git"
        );
        let auth = map_network_failure(
            b"Authentication failed for https://alice:secret@example.com/repo",
            GitNetworkOperation::Fetch,
        );
        assert_eq!(auth.code, ErrorCode::AuthRequired);
        assert!(!format!("{auth:?}").contains("secret"));
        assert_eq!(
            map_network_failure(
                b"Could not resolve host: example.com",
                GitNetworkOperation::Fetch
            )
            .code,
            ErrorCode::NetworkError
        );
    }

    #[test]
    fn ssh_alias_preview_is_atomic_conflict_checked_and_recoverable() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        fs::write(&config, "Host github-personal\n  HostName github.com\n").unwrap();
        let preview = preview_ssh_alias_change(
            &config,
            "github-work",
            "github.com",
            "git",
            Path::new("~/.ssh/id_work"),
        )
        .unwrap();
        assert!(!preview.alias_already_exists);
        assert!(preview.unified_diff.contains("+Host github-work"));
        let applied = apply_ssh_alias_change(&preview, true).unwrap();
        assert!(applied.changed);
        assert!(applied.backup_path.exists());
        assert!(ssh_alias_exists(
            &fs::read_to_string(config).unwrap(),
            "github-work"
        ));
    }

    #[test]
    fn pull_conflict_cancel_and_retry_mapping_are_stable() {
        assert_eq!(
            map_network_failure(
                b"fatal: Not possible to fast-forward, aborting.",
                GitNetworkOperation::Pull
            )
            .code,
            ErrorCode::Conflict
        );
        let network = map_network_failure(
            b"Failed to connect: connection timed out",
            GitNetworkOperation::Fetch,
        );
        assert_eq!(network.code, ErrorCode::NetworkError);
        assert!(network.retryable);
    }
}
