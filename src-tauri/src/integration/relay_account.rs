//! Reviewed removal of a single, unreferenced VR account; never uses credentials.
use super::{
    api_error, failure,
    relay_handoff::Engine,
    relay_read::{parse_account, parse_accounts, valid_selector, Account},
    success, ApiResult, AppState, ErrorCode,
};
use crate::error::ApiError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, Instant};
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
pub enum AccountRemovalRequest {
    Preview {
        alias: String,
    },
    Confirm {
        alias: String,
        confirmation_id: Uuid,
    },
    Discard {
        confirmation_id: Uuid,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum AccountRemovalReadout {
    Preview(RemovalPreview),
    Removed(Vec<Account>),
    Rejected(String),
    Unknown,
    Discarded(bool),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovalPreview {
    account: Account,
    reference_count: u64,
    unavailable_count: u64,
    confirmation_id: Option<Uuid>,
}

struct Approval {
    id: Uuid,
    at: Instant,
    account: Account,
    remaining: Vec<Account>,
    engine: Engine,
    token: String,
}

#[derive(Default)]
pub(crate) struct AccountRemovalSession(Mutex<Option<Approval>>);

impl AppState {
    pub async fn relay_account_removal(
        &self,
        request: AccountRemovalRequest,
    ) -> ApiResult<AccountRemovalReadout> {
        match self.account_removal_request(request).await {
            Ok(result) => success(result),
            Err(error) => failure(error),
        }
    }

    async fn account_removal_request(
        &self,
        request: AccountRemovalRequest,
    ) -> Result<AccountRemovalReadout, ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Reviewed account removal requires Linux.",
                false,
            ));
        }
        let mut session = self.account_removal_session.0.lock().await;
        if session.as_ref().is_some_and(|p| p.at.elapsed() >= TTL) {
            *session = None;
        }
        match request {
            AccountRemovalRequest::Preview { alias } => {
                *session = None;
                if !valid_selector(&alias) {
                    return Err(api_error(
                        ErrorCode::InvalidArgument,
                        "Select a valid account alias.",
                        false,
                    ));
                }
                let engine = self.handoff_engine().await?;
                self.account_removal_capabilities(&engine).await?;
                let review = self
                    .call_handoff(&engine, &["git", "account", "remove-preview", &alias])
                    .await?;
                let account = parse_account(&review["account"])?;
                let reference_count = review["referenceCount"].as_u64().ok_or_else(invalid)?;
                let unavailable_count = review["unavailableCount"].as_u64().ok_or_else(invalid)?;
                if account.alias != alias
                    || review["onlineChecked"] != false
                    || review["coverageComplete"] != (unavailable_count == 0)
                {
                    return Err(invalid());
                }
                let confirmation_id = if reference_count == 0 && unavailable_count == 0 {
                    let token = review["reviewToken"]
                        .as_str()
                        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                        .ok_or_else(invalid)?;
                    let mut remaining = self.read_reviewed_account_directory(&engine).await?;
                    let index = remaining
                        .iter()
                        .position(|a| a == &account)
                        .ok_or_else(stale)?;
                    remaining.remove(index);
                    let id = Uuid::new_v4();
                    *session = Some(Approval {
                        id,
                        at: Instant::now(),
                        account: account.clone(),
                        remaining,
                        engine,
                        token: token.into(),
                    });
                    Some(id)
                } else {
                    if !review.get("reviewToken").is_some_and(Value::is_null) {
                        return Err(invalid());
                    }
                    None
                };
                Ok(AccountRemovalReadout::Preview(RemovalPreview {
                    account,
                    reference_count,
                    unavailable_count,
                    confirmation_id,
                }))
            }
            AccountRemovalRequest::Confirm {
                alias,
                confirmation_id,
            } => {
                if !session
                    .as_ref()
                    .is_some_and(|a| a.id == confirmation_id && a.account.alias == alias)
                {
                    return Ok(AccountRemovalReadout::Rejected(stale().message));
                }
                let approval = session.take().expect("checked under lock");
                Ok(self.apply_account_removal(approval).await)
            }
            AccountRemovalRequest::Discard { confirmation_id } => {
                let found = session.as_ref().is_some_and(|a| a.id == confirmation_id);
                if found {
                    *session = None;
                }
                Ok(AccountRemovalReadout::Discarded(found))
            }
        }
    }

    async fn account_removal_capabilities(&self, engine: &Engine) -> Result<(), ApiError> {
        let capabilities = self.call_handoff(engine, &["capabilities"]).await?;
        let commands = capabilities["commands"].as_array().ok_or_else(invalid)?;
        for (name, read_only) in [
            ("git.account.remove-preview", true),
            ("git.account.list", true),
            ("git.account.remove", false),
        ] {
            let mut entries = commands.iter().filter(|op| op["name"] == name);
            if !entries.next().is_some_and(|op| {
                op["readOnly"] == read_only
                    && op["requiresNetwork"] == false
                    && (op["mayRequireNetwork"].is_null() || op["mayRequireNetwork"] == false)
                    && (read_only
                        || (op["argumentsSchema"]["properties"]["expectedReview"]["type"]
                            == "string"
                            && op["argumentsSchema"]["properties"]["yes"]["const"] == true))
            }) || entries.next().is_some()
            {
                return Err(api_error(
                    ErrorCode::ProtocolMismatch,
                    "Approved VR lacks offline reviewed account removal. No account was changed.",
                    false,
                ));
            }
        }
        Ok(())
    }

    pub(super) async fn read_reviewed_account_directory(
        &self,
        engine: &Engine,
    ) -> Result<Vec<Account>, ApiError> {
        let mut list = parse_accounts(
            self.call_handoff(engine, &["git", "account", "list"])
                .await?,
        )?;
        list.sort_unstable_by(|a, b| a.alias.cmp(&b.alias));
        Ok(list)
    }

    async fn apply_account_removal(&self, a: Approval) -> AccountRemovalReadout {
        let gate = async {
            self.account_removal_capabilities(&a.engine).await?;
            if self.handoff_engine().await? != a.engine || a.at.elapsed() >= TTL {
                return Err(stale());
            }
            Ok(())
        }
        .await;
        if let Err(error) = gate {
            return AccountRemovalReadout::Rejected(error.message);
        }
        let receipt = match self
            .call_handoff(
                &a.engine,
                &[
                    "git",
                    "account",
                    "remove",
                    &a.account.alias,
                    &format!("--expected-review={}", a.token),
                    "--yes",
                ],
            )
            .await
        {
            Ok(receipt) => receipt,
            Err(error)
                if matches!(
                    error.code,
                    ErrorCode::Conflict
                        | ErrorCode::NotFound
                        | ErrorCode::InvalidArgument
                        | ErrorCode::SecurityBlocked
                ) =>
            {
                return AccountRemovalReadout::Rejected(error.message)
            }
            Err(_) => return AccountRemovalReadout::Unknown,
        };
        if parse_account(&receipt["removed"]).ok().as_ref() != Some(&a.account)
            || !self
                .handoff_engine()
                .await
                .is_ok_and(|engine| engine == a.engine)
        {
            return AccountRemovalReadout::Unknown;
        }
        match self.read_reviewed_account_directory(&a.engine).await {
            Ok(list) if list == a.remaining => AccountRemovalReadout::Removed(list),
            _ => AccountRemovalReadout::Unknown,
        }
    }
}

fn invalid() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VR did not return a valid offline account removal review.",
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
