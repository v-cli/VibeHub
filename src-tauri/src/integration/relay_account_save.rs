//! Short-lived approvals for explicit GitHub.com subject verification and account saves.
use super::{
    api_error, failure,
    local_git_identity::valid_github_login,
    relay_handoff::Engine,
    relay_read::{parse_account, valid_selector, Account},
    success, ApiResult, AppState, ErrorCode,
};
use crate::error::ApiError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AccountSaveRequest {
    Preview {
        alias: String,
        mode: SaveMode,
        login: String,
    },
    Confirm {
        confirmation_id: Uuid,
        verify_online: bool,
    },
    Discard {
        confirmation_id: Uuid,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveMode {
    Add,
    Update,
}
impl SaveMode {
    fn key(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Update => "update",
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum AccountSaveReadout {
    Preview(SavePreview),
    Saved(SavedAccounts),
    Rejected(String),
    Unknown,
    Discarded(bool),
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Fetch,
    Push,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reference {
    pair_id: Uuid,
    pair_name: Option<String>,
    remote: String,
    direction: Direction,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePreview {
    alias: String,
    mode: SaveMode,
    login: String,
    before: Option<Account>,
    source_matches: bool,
    references: Vec<Reference>,
    confirmation_id: Uuid,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAccounts {
    account: Account,
    directory: Vec<Account>,
    changed: bool,
}

struct Approval {
    at: Instant,
    review: SavePreview,
    token: String,
    remaining: Vec<Account>,
    engine: Engine,
    gh: Engine,
}

#[derive(Default)]
pub(crate) struct AccountSaveSession(Mutex<Option<Approval>>);

impl AppState {
    pub async fn relay_account_save(
        &self,
        request: AccountSaveRequest,
    ) -> ApiResult<AccountSaveReadout> {
        match self.account_save_request(request).await {
            Ok(value) => success(value),
            Err(error) => failure(error),
        }
    }

    async fn account_save_request(
        &self,
        request: AccountSaveRequest,
    ) -> Result<AccountSaveReadout, ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Reviewed GitHub account changes require Linux.",
                false,
            ));
        }
        let mut session = self.account_save_session.0.lock().await;
        if session.as_ref().is_some_and(|a| a.at.elapsed() >= TTL) {
            *session = None;
        }
        match request {
            AccountSaveRequest::Preview { alias, mode, login } => {
                *session = None;
                if !valid_selector(&alias) || !valid_github_login(&login) {
                    return Err(api_error(
                        ErrorCode::InvalidArgument,
                        "Specify a valid account alias and GitHub login.",
                        false,
                    ));
                }
                let engine = self.handoff_engine().await?;
                self.account_save_capabilities(&engine).await?;
                let gh = self.reviewed_gh_engine().await?;
                let approval = self
                    .prepare_account_save(engine, gh, alias, mode, login)
                    .await?;
                let preview = approval.review.clone();
                *session = Some(approval);
                Ok(AccountSaveReadout::Preview(preview))
            }
            AccountSaveRequest::Confirm {
                confirmation_id,
                verify_online,
            } => {
                if !verify_online {
                    return Ok(AccountSaveReadout::Rejected("GitHub.com verification requires explicit consent. No account was changed.".into()));
                }
                if session
                    .as_ref()
                    .is_none_or(|a| a.review.confirmation_id != confirmation_id)
                {
                    return Ok(AccountSaveReadout::Rejected(stale().message));
                }
                Ok(self
                    .apply_account_save(session.take().expect("checked under lock"))
                    .await)
            }
            AccountSaveRequest::Discard { confirmation_id } => {
                let matched = session
                    .as_ref()
                    .is_some_and(|a| a.review.confirmation_id == confirmation_id);
                if matched {
                    *session = None;
                }
                Ok(AccountSaveReadout::Discarded(matched))
            }
        }
    }

    async fn prepare_account_save(
        &self,
        engine: Engine,
        gh: Engine,
        alias: String,
        mode: SaveMode,
        login: String,
    ) -> Result<Approval, ApiError> {
        let data = self
            .account_save_preview(&engine, &gh, &alias, mode, &login)
            .await?;
        let before = preview_account(&data, &alias, mode, &login)?;
        let references = references(&data)?;
        if mode == SaveMode::Add && !references.is_empty() {
            return Err(invalid());
        }
        let token = data["reviewToken"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or_else(invalid)?;
        let mut remaining = self.read_reviewed_account_directory(&engine).await?;
        if remaining.iter().find(|a| a.alias == alias) != before.as_ref() {
            return Err(stale());
        }
        remaining.retain(|a| a.alias != alias);
        Ok(Approval {
            at: Instant::now(),
            review: SavePreview {
                alias,
                mode,
                login,
                before,
                source_matches: data["sourceMatches"].as_bool().ok_or_else(invalid)?,
                references,
                confirmation_id: Uuid::new_v4(),
            },
            token: token.into(),
            remaining,
            engine,
            gh,
        })
    }

    async fn account_save_preview(
        &self,
        engine: &Engine,
        gh: &Engine,
        alias: &str,
        mode: SaveMode,
        login: &str,
    ) -> Result<Value, ApiError> {
        self.call_handoff(
            engine,
            &[
                "git",
                "account",
                "save-preview",
                alias,
                &format!("--mode={}", mode.key()),
                &format!("--login={login}"),
                &format!("--gh-path={}", gh.binary.display()),
            ],
        )
        .await
    }

    async fn account_save_capabilities(&self, engine: &Engine) -> Result<(), ApiError> {
        let caps = self.call_handoff(engine, &["capabilities"]).await?;
        for (name, read_only) in [
            ("git.account.save-preview", true),
            ("git.account.list", true),
            ("git.account.save-reviewed", false),
        ] {
            let mut matching = caps["commands"]
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .filter(|op| op["name"] == name);
            if matching.next().is_none_or(|op| {
                op["readOnly"] != read_only
                    || op["requiresNetwork"] != !read_only
                    || (read_only
                        && !op["mayRequireNetwork"].is_null()
                        && op["mayRequireNetwork"] != false)
                    || (!read_only
                        && (op["argumentsSchema"]["properties"]["expectedReview"]["type"]
                            != "string"
                            || op["argumentsSchema"]["properties"]["verifyOnline"]["const"]
                                != true))
            }) || matching.next().is_some()
            {
                return Err(api_error(ErrorCode::ProtocolMismatch, "Approved VR lacks reviewed account registration or update. No account was changed.", false));
            }
        }
        Ok(())
    }

    async fn apply_account_save(&self, a: Approval) -> AccountSaveReadout {
        let gate = async {
            self.account_save_capabilities(&a.engine).await?;
            if self.handoff_engine().await? != a.engine
                || self.reviewed_gh_engine().await? != a.gh
                || a.at.elapsed() >= TTL
            {
                return Err(stale());
            }
            Ok(())
        }
        .await;
        if let Err(error) = gate {
            return AccountSaveReadout::Rejected(error.message);
        }
        let review = &a.review;
        let data = match self
            .call_handoff(
                &a.engine,
                &[
                    "git",
                    "account",
                    "save-reviewed",
                    &review.alias,
                    &format!("--mode={}", review.mode.key()),
                    &format!("--login={}", review.login),
                    &format!("--gh-path={}", a.gh.binary.display()),
                    &format!("--expected-review={}", a.token),
                    "--verify-online",
                ],
            )
            .await
        {
            Ok(data) => data,
            Err(error)
                if matches!(
                    error.code,
                    ErrorCode::Conflict
                        | ErrorCode::NotFound
                        | ErrorCode::DependencyMissing
                        | ErrorCode::InvalidArgument
                        | ErrorCode::SecurityBlocked
                ) =>
            {
                return AccountSaveReadout::Rejected(error.message)
            }
            Err(_) => return AccountSaveReadout::Unknown,
        };
        match self.account_save_readback(&a, data).await {
            Ok(saved) => AccountSaveReadout::Saved(saved),
            Err(_) => AccountSaveReadout::Unknown,
        }
    }

    async fn account_save_readback(
        &self,
        a: &Approval,
        data: Value,
    ) -> Result<SavedAccounts, ApiError> {
        let review = &a.review;
        let account = parse_account(&data["account"])?;
        let changed = data["changed"].as_bool().ok_or_else(invalid)?;
        if account.alias != review.alias
            || !account.login.eq_ignore_ascii_case(&review.login)
            || review
                .before
                .as_ref()
                .is_some_and(|before| before.subject != account.subject)
            || (review.mode == SaveMode::Add && !changed)
            || (!changed && review.before.as_ref() != Some(&account))
            || data["mode"] != review.mode.key()
            || data["authenticationVerified"] != true
            || data["repositoryPermissionsChecked"] != false
            || references(&data)? != review.references
            || self.handoff_engine().await? != a.engine
        {
            return Err(invalid());
        }
        let directory = self.read_reviewed_account_directory(&a.engine).await?;
        if directory.iter().find(|live| live.alias == account.alias) != Some(&account)
            || !directory
                .iter()
                .filter(|live| live.alias != account.alias)
                .eq(a.remaining.iter())
        {
            return Err(invalid());
        }
        // Inspect references again without any credential access. Add becomes update for this read only.
        let live = self
            .account_save_preview(
                &a.engine,
                &a.gh,
                &account.alias,
                SaveMode::Update,
                &account.login,
            )
            .await?;
        if preview_account(&live, &account.alias, SaveMode::Update, &account.login)?.as_ref()
            != Some(&account)
            || live["sourceMatches"] != true
            || references(&live)? != review.references
        {
            return Err(invalid());
        }
        Ok(SavedAccounts {
            account,
            directory,
            changed,
        })
    }
}

fn preview_account(
    data: &Value,
    alias: &str,
    mode: SaveMode,
    login: &str,
) -> Result<Option<Account>, ApiError> {
    if data["alias"] != alias
        || data["mode"] != mode.key()
        || data["login"] != login
        || data["onlineChecked"] != false
        || data["requiresOnlineVerification"] != true
    {
        return Err(invalid());
    }
    match mode {
        SaveMode::Add if data.get("before").is_some_and(Value::is_null) => Ok(None),
        SaveMode::Update => {
            let before = parse_account(&data["before"])?;
            if before.alias != alias {
                return Err(invalid());
            }
            Ok(Some(before))
        }
        SaveMode::Add => Err(invalid()),
    }
}
fn references(value: &Value) -> Result<Vec<Reference>, ApiError> {
    let rows: Vec<Reference> =
        serde_json::from_value(value["references"].clone()).map_err(|_| invalid())?;
    let mut seen = HashSet::new();
    if rows.iter().any(|r| {
        !valid_selector(&r.remote)
            || r.pair_name.as_deref().is_some_and(|n| !valid_selector(n))
            || !seen.insert((r.pair_id, &r.remote, r.direction))
    }) {
        return Err(invalid());
    }
    Ok(rows)
}
fn invalid() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VR did not return consistent account review or readback evidence.",
        false,
    )
}
fn stale() -> ApiError {
    api_error(
        ErrorCode::Conflict,
        "Account or review changed, expired, or was already used. Inspect and review again.",
        false,
    )
}
