//! Relay's desktop reader has no write, login, network or arbitrary CLI operation.
use super::{
    api_error, database_error, display_name, failure, fs, local_git_identity, now_rfc3339,
    stored_tool_info, success, ApiResult, AppState, ErrorCode, LocalGitIdentity, OsString, Path,
    PathBuf, ToolInfo, Value, TOOL_NAMES,
};
use crate::{
    error::ApiError,
    repositories::{ProjectRepository, ToolInstallationRepository},
    security::redact::redact,
    services::{
        tool_registry::{discover_candidates, ToolCandidate},
        workbench::{VrExcludePreview, VrPair, VrPairList},
    },
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[cfg(test)]
mod tests;

#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RelayRead {
    Pairs {
        project_id: String,
    },
    Pair {
        project_id: String,
        pair_id: String,
    },
    ExcludePreview {
        project_id: String,
        pair_id: String,
        exclude: String,
    },
    Tools {},
    Accounts {},
    Account {
        alias: String,
    },
    IdentityCoverage {},
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum RelayReadout {
    Pairs(PairMatches),
    Pair(Box<PairReadout>),
    ExcludePreview(Box<VrExcludePreview>),
    Tools(ToolReadout),
    Accounts(Vec<Account>),
    Account(AccountDetail),
    IdentityCoverage(IdentityCoverage),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairMatches {
    pub(super) pairs: Vec<VrPair>,
    pub(super) unavailable_roots: usize,
}

#[derive(Debug, Serialize)]
pub struct PairReadout {
    worktree: ApiResult<Worktree>,
    identity: ApiResult<LocalGitIdentity>,
}

#[derive(Debug, Serialize)]
pub struct Worktree {
    branch: Option<String>,
    clean: bool,
    changed: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolReadout {
    checked_at: String,
    rows: Vec<ToolRow>,
}

#[derive(Debug, Serialize)]
pub struct ToolRow {
    id: &'static str,
    name: String,
    candidates: Vec<ToolCandidate>,
    cached: Option<ToolInfo>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAccount {
    provider: String,
    host: String,
    alias: String,
    login: String,
    github_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Account {
    pub(super) alias: String,
    pub(super) login: String,
    pub(super) subject: String,
}

#[derive(Debug, Serialize)]
pub struct AccountDetail {
    account: Account,
    bindings: Vec<Binding>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Binding {
    pair_id: String,
    pair_name: String,
    remote: String,
    direction: Direction,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Fetch,
    Push,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityCoverage {
    inspected_pairs: usize,
    unavailable_pairs: Vec<String>,
    orphaned_bindings: usize,
}

impl AppState {
    pub async fn read_relay(&self, request: RelayRead) -> ApiResult<RelayReadout> {
        envelope(self.relay_read(request).await)
    }

    async fn relay_read(&self, request: RelayRead) -> Result<RelayReadout, ApiError> {
        Ok(match request {
            RelayRead::Tools {} => RelayReadout::Tools(self.relay_tools()?),
            RelayRead::Pairs { project_id } => {
                RelayReadout::Pairs(self.relay_matches(&project_id).await?)
            }
            RelayRead::Pair {
                project_id,
                pair_id,
            } => {
                if Uuid::parse_str(&pair_id).is_err() {
                    return Err(api_error(
                        ErrorCode::InvalidArgument,
                        "Choose a listed VibeRemote Pair.",
                        false,
                    ));
                }
                let before = take_pair(self.relay_matches(&project_id).await?, &pair_id)?;
                let worktree = self
                    .relay_vr("git.status", &["git", "status", &pair_id])
                    .await
                    .and_then(|value| parse_worktree(&pair_id, value));
                let identity = match self
                    .relay_vr("git.identity-check", &["git", "identity-check", &pair_id])
                    .await
                {
                    Ok(data) => self.parse_local_identity(&pair_id, data).await,
                    Err(error) => Err(error),
                };
                let after = take_pair(self.relay_matches(&project_id).await?, &pair_id)?;
                if before != after {
                    return Err(api_error(
                        ErrorCode::Conflict,
                        "Pair changed during the inspection. Select it again.",
                        true,
                    ));
                }
                RelayReadout::Pair(Box::new(PairReadout {
                    worktree: envelope(worktree),
                    identity: envelope(identity),
                }))
            }
            RelayRead::ExcludePreview {
                project_id,
                pair_id,
                exclude,
            } => {
                if Uuid::parse_str(&pair_id).is_err() || !super::exclude::valid_exclude(&exclude) {
                    return Err(api_error(
                        ErrorCode::InvalidArgument,
                        "Select a VR Pair and enter one exclude glob.",
                        false,
                    ));
                }
                let before = self.relay_selected_pair(&project_id, &pair_id).await?;
                let value = self
                    .relay_vr(
                        "profile.preview-exclude",
                        &[
                            "profile",
                            "preview-exclude",
                            &format!("--pair={pair_id}"),
                            &format!("--exclude={exclude}"),
                        ],
                    )
                    .await?;
                let preview: VrExcludePreview =
                    serde_json::from_value(value).map_err(|_| malformed())?;
                if preview.pair_id != pair_id {
                    return Err(malformed());
                }
                if before != self.relay_selected_pair(&project_id, &pair_id).await? {
                    return Err(api_error(
                        ErrorCode::Conflict,
                        "Pair changed during the inspection. Select it again.",
                        true,
                    ));
                }
                RelayReadout::ExcludePreview(Box::new(preview))
            }
            RelayRead::Accounts {} => RelayReadout::Accounts(parse_accounts(
                self.relay_vr("git.account.list", &["git", "account", "list"])
                    .await?,
            )?),
            RelayRead::Account { alias } => {
                if !valid_selector(&alias) {
                    return Err(api_error(
                        ErrorCode::InvalidArgument,
                        "Choose a listed account alias.",
                        false,
                    ));
                }
                RelayReadout::Account(parse_account_detail(
                    &alias,
                    self.relay_vr("git.account.show", &["git", "account", "show", &alias])
                        .await?,
                )?)
            }
            RelayRead::IdentityCoverage {} => {
                RelayReadout::IdentityCoverage(parse_identity_coverage(
                    self.relay_vr("git.identity-list", &["git", "identity-list"])
                        .await?,
                )?)
            }
        })
    }

    fn relay_tools(&self) -> Result<ToolReadout, ApiError> {
        let stored = self.repository.list_tools().map_err(|_| database_error())?;
        let config = self.discovery_config();
        let rows = TOOL_NAMES
            .into_iter()
            .map(|id| ToolRow {
                id,
                name: display_name(id).into(),
                candidates: discover_candidates(&config, id),
                cached: stored
                    .iter()
                    .find(|item| item.tool_name == id)
                    .map(stored_tool_info),
            })
            .collect();
        Ok(ToolReadout {
            checked_at: now_rfc3339(),
            rows,
        })
    }

    pub(super) fn relay_project_root(&self, project_id: &str) -> Result<PathBuf, ApiError> {
        let project = self
            .repository
            .get_project(project_id)
            .map_err(|err| err.to_api_error())?
            .filter(|project| !project.hidden && !project.missing)
            .ok_or_else(|| {
                api_error(
                    ErrorCode::NotFound,
                    "Choose a visible registered project.",
                    false,
                )
            })?;
        canonical_dir(Path::new(&project.path))
            .filter(|root| super::workspace_path_key(root) == project.path_key)
            .ok_or_else(|| {
                api_error(
                    ErrorCode::IoError,
                    "Registered private directory is unavailable.",
                    false,
                )
            })
    }

    pub(super) async fn relay_selected_pair(
        &self,
        project_id: &str,
        pair_id: &str,
    ) -> Result<VrPair, ApiError> {
        take_pair(self.relay_matches(project_id).await?, pair_id)
    }

    pub(super) async fn relay_matches(&self, project_id: &str) -> Result<PairMatches, ApiError> {
        let root = self.relay_project_root(project_id)?;
        let value = self.relay_vr("pair.list", &["pair", "list"]).await?;
        let registry: VrPairList = serde_json::from_value(value).map_err(|_| malformed())?;
        if self.relay_project_root(project_id)? != root {
            return Err(api_error(
                ErrorCode::Conflict,
                "Project directory changed during the inspection.",
                true,
            ));
        }
        match_pairs(&root, registry.pairs)
    }

    pub(super) async fn atlas_service_accounts(&self) -> Result<Vec<Account>, ApiError> {
        parse_accounts(
            self.relay_vr("git.account.list", &["git", "account", "list"])
                .await?,
        )
    }

    async fn relay_vr(&self, operation: &str, args: &[&str]) -> Result<Value, ApiError> {
        // Never use vr_executable's discovery/refresh fallback here: it creates
        // tasks and updates the inventory. Relay only uses previously approved tools.
        let binary = self.relay_vr_binary()?;
        let capabilities = self
            .run_vr2(
                &binary,
                &["capabilities".into()],
                &Uuid::new_v4().to_string(),
            )
            .await?;
        require_offline(&capabilities, operation)?;
        if fs::canonicalize(&binary).ok().as_deref() != Some(binary.as_path()) {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Approved VibeRemote path changed.",
                false,
            ));
        }
        let args: Vec<OsString> = args.iter().copied().map(Into::into).collect();
        self.run_vr2(&binary, &args, &Uuid::new_v4().to_string())
            .await
    }

    pub(super) fn relay_vr_binary(&self) -> Result<PathBuf, ApiError> {
        let binary = self
            .healthy_tool_executable(
                "vr",
                "No healthy approved VibeRemote installation. Review CLI Tools.",
            )
            .map_err(|error| {
                if error.code == ErrorCode::DependencyMissing
                    && discover_candidates(&self.discovery_config(), "vr")
                        .iter()
                        .any(|c| !c.trusted)
                {
                    api_error(
                        ErrorCode::SecurityBlocked,
                        "VibeRemote PATH candidate is untrusted; no program was started.",
                        false,
                    )
                } else {
                    error
                }
            })?;
        if !binary.is_file() || fs::canonicalize(&binary).ok().as_deref() != Some(binary.as_path())
        {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Approved VibeRemote path is no longer valid.",
                false,
            ));
        }
        Ok(binary)
    }
}

fn envelope<T>(result: Result<T, ApiError>) -> ApiResult<T> {
    match result {
        Ok(value) => success(value),
        Err(error) => failure(error),
    }
}

fn malformed() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VibeRemote did not return a valid offline Relay report.",
        false,
    )
}

fn canonical_dir(path: &Path) -> Option<PathBuf> {
    path.is_absolute()
        .then(|| fs::canonicalize(path).ok())
        .flatten()
        .filter(|root| root.is_dir())
}

fn match_pairs(root: &Path, pairs: Vec<VrPair>) -> Result<PairMatches, ApiError> {
    let mut found = Vec::new();
    let mut unavailable_roots = 0;
    let mut ids = HashSet::new();
    for pair in pairs {
        if Uuid::parse_str(&pair.id).is_err() || !ids.insert(pair.id.clone()) {
            return Err(malformed());
        }
        match canonical_dir(Path::new(&pair.private_root)) {
            Some(private) if private == root => found.push(pair),
            Some(_) => (),
            None => unavailable_roots += 1,
        }
    }
    Ok(PairMatches {
        pairs: found,
        unavailable_roots,
    })
}

fn take_pair(matches: PairMatches, id: &str) -> Result<VrPair, ApiError> {
    matches
        .pairs
        .into_iter()
        .find(|pair| pair.id == id)
        .ok_or_else(|| {
            api_error(
                ErrorCode::NotFound,
                "The selected VR Pair does not match this project's private root.",
                false,
            )
        })
}

fn require_offline(capabilities: &Value, operation: &str) -> Result<(), ApiError> {
    let mut matching = capabilities["commands"]
        .as_array()
        .ok_or_else(malformed)?
        .iter()
        .filter(|cmd| cmd["name"] == operation);
    if !matching
        .next()
        .is_some_and(|cmd| cmd["readOnly"] == true && cmd["requiresNetwork"] == false)
        || matching.next().is_some()
    {
        return Err(api_error(
            ErrorCode::ProtocolMismatch,
            "Installed VibeRemote does not advertise this offline read capability.",
            false,
        ));
    }
    Ok(())
}

fn parse_worktree(pair_id: &str, value: Value) -> Result<Worktree, ApiError> {
    let identity = &value["identity"];
    if identity["pairId"] != pair_id
        || identity["authenticationVerified"] != false
        || identity["authorizationGranted"] != false
        || value["remoteChecked"] != false
    {
        return Err(malformed());
    }
    let clean = value["clean"].as_bool().ok_or_else(malformed)?;
    let changed = value["entries"].as_array().ok_or_else(malformed)?.len();
    let branch: Option<String> =
        serde_json::from_value(identity.get("branch").ok_or_else(malformed)?.clone())
            .map_err(|_| malformed())?;
    if clean != (changed == 0) {
        return Err(malformed());
    }
    Ok(Worktree {
        branch: branch.map(|value| redact(&value)),
        clean,
        changed,
    })
}

pub(super) fn valid_selector(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && !name.starts_with('-')
        && !matches!(name, "." | "..")
        && Uuid::parse_str(name).is_err()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub(super) fn parse_account(value: &Value) -> Result<Account, ApiError> {
    let raw: RawAccount = serde_json::from_value(value.clone()).map_err(|_| malformed())?;
    if raw.provider != "github"
        || raw.host != "github.com"
        || raw.github_id == 0
        || !valid_selector(&raw.alias)
        || !local_git_identity::valid_github_login(&raw.login)
    {
        return Err(malformed());
    }
    Ok(Account {
        alias: raw.alias,
        login: raw.login,
        subject: raw.github_id.to_string(),
    })
}

pub(super) fn parse_accounts(value: Value) -> Result<Vec<Account>, ApiError> {
    let mut aliases = HashSet::new();
    value["accounts"]
        .as_array()
        .ok_or_else(malformed)?
        .iter()
        .map(|row| {
            let account = parse_account(row)?;
            if !aliases.insert(account.alias.clone()) {
                return Err(malformed());
            }
            Ok(account)
        })
        .collect()
}

fn parse_account_detail(alias: &str, value: Value) -> Result<AccountDetail, ApiError> {
    let account = parse_account(&value["account"])?;
    if account.alias != alias || value["onlineChecked"] != false {
        return Err(malformed());
    }
    let mut seen = HashSet::new();
    let bindings = value["bindings"]
        .as_array()
        .ok_or_else(malformed)?
        .iter()
        .map(|row| {
            let id = row["pair"]["id"]
                .as_str()
                .filter(|id| Uuid::parse_str(id).is_ok())
                .ok_or_else(malformed)?;
            let name = row["pair"]["name"]
                .as_str()
                .filter(|name| valid_selector(name))
                .ok_or_else(malformed)?;
            let remote = row["remote"]
                .as_str()
                .filter(|name| valid_selector(name))
                .ok_or_else(malformed)?;
            let direction =
                serde_json::from_value(row["direction"].clone()).map_err(|_| malformed())?;
            if !seen.insert((id, remote, direction)) {
                return Err(malformed());
            }
            Ok(Binding {
                pair_id: id.into(),
                pair_name: name.into(),
                remote: remote.into(),
                direction,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AccountDetail { account, bindings })
}

fn parse_identity_coverage(value: Value) -> Result<IdentityCoverage, ApiError> {
    if value["onlineRequested"] != false {
        return Err(malformed());
    }
    let mut seen = HashSet::new();
    let mut coverage = IdentityCoverage {
        inspected_pairs: 0,
        unavailable_pairs: Vec::new(),
        orphaned_bindings: 0,
    };
    for report in value["identities"].as_array().ok_or_else(malformed)? {
        let pair = &report["pair"];
        let id = pair["id"]
            .as_str()
            .filter(|id| Uuid::parse_str(id).is_ok())
            .ok_or_else(malformed)?;
        if !seen.insert(id) {
            return Err(malformed());
        }
        if report["error"].is_object() {
            let name = pair["name"]
                .as_str()
                .filter(|name| valid_selector(name))
                .ok_or_else(malformed)?;
            coverage.unavailable_pairs.push(name.into());
        } else {
            local_git_identity::parse_report(id, report.clone())?;
            coverage.inspected_pairs += 1;
            coverage.orphaned_bindings += report["orphanedBindings"]
                .as_array()
                .ok_or_else(malformed)?
                .len();
        }
    }
    if value["unavailableCount"].as_u64() != Some(coverage.unavailable_pairs.len() as u64) {
        return Err(malformed());
    }
    Ok(coverage)
}
