//! Non-destructive Git identity helpers. This module reads public configuration
//! metadata only and produces previews; it never reads private key contents or
//! writes `~/.ssh/config`.

use crate::security::redact::redact;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigPreview {
    pub config_path: PathBuf,
    pub backup_path: PathBuf,
    pub host_alias: String,
    pub proposed_block: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCredentialHelperStatus {
    pub configured: bool,
    pub helpers: Vec<String>,
    pub git_credential_manager_detected: bool,
}

pub fn sanitize_remote_url(url: &str) -> String {
    redact(url)
}

pub fn ssh_host_alias(remote: &str) -> Option<String> {
    if let Some(rest) = remote.strip_prefix("ssh://") {
        let authority = rest.split('/').next()?;
        return authority
            .rsplit('@')
            .next()
            .and_then(|host| host.split(':').next())
            .filter(|host| !host.is_empty())
            .map(str::to_owned);
    }
    let (authority, _) = remote.split_once(':')?;
    authority
        .rsplit('@')
        .next()
        .filter(|host| !host.is_empty())
        .map(str::to_owned)
}

pub fn preview_ssh_config(
    config_path: &Path,
    host_alias: &str,
    hostname: &str,
    user: Option<&str>,
    identity_file: Option<&Path>,
) -> SshConfigPreview {
    let mut block = format!("Host {host_alias}\n  HostName {hostname}\n");
    if let Some(user) = user {
        block.push_str(&format!("  User {user}\n"));
    }
    if let Some(identity_file) = identity_file {
        // Persist/display only the key path. Private key contents are never read.
        block.push_str(&format!("  IdentityFile {}\n", identity_file.display()));
    }
    SshConfigPreview {
        config_path: config_path.to_path_buf(),
        backup_path: config_path.with_extension("vibegui.bak"),
        host_alias: host_alias.to_owned(),
        proposed_block: block,
    }
}

pub fn detect_credential_helpers(configured_helpers: &[String]) -> GitCredentialHelperStatus {
    let helpers = configured_helpers
        .iter()
        .map(|helper| redact(helper))
        .collect::<Vec<_>>();
    let git_credential_manager_detected = helpers.iter().any(|helper| {
        let lower = helper.to_ascii_lowercase();
        lower.contains("manager") || lower.contains("git-credential-manager")
    });
    GitCredentialHelperStatus {
        configured: !helpers.is_empty(),
        helpers,
        git_credential_manager_detected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_https_credentials_and_detects_ssh_aliases() {
        let safe = sanitize_remote_url("https://alice:secret@example.com/team/repo.git");
        assert!(!safe.contains("alice:secret"));
        assert_eq!(
            ssh_host_alias("git@github-work:team/repo.git").as_deref(),
            Some("github-work")
        );
        assert_eq!(
            ssh_host_alias("ssh://git@gitlab-work/team/repo.git").as_deref(),
            Some("gitlab-work")
        );
    }

    #[test]
    fn ssh_preview_is_non_destructive_and_contains_only_path_metadata() {
        let preview = preview_ssh_config(
            Path::new("/home/test/.ssh/config"),
            "github-work",
            "github.com",
            Some("git"),
            Some(Path::new("/home/test/.ssh/id_work")),
        );
        assert_eq!(
            preview.backup_path,
            PathBuf::from("/home/test/.ssh/config.vibegui.bak")
        );
        assert!(preview
            .proposed_block
            .contains("IdentityFile /home/test/.ssh/id_work"));
    }
}
