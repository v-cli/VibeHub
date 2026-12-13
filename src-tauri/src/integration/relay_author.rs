//! Short-lived Hub approvals for the VR-owned, offline Pair author record.
use super::{
    api_error, failure,
    relay_handoff::{Engine, Target},
    success, ApiResult, AppState, ErrorCode,
};
use crate::{error::ApiError, security::redact::redact};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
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
pub enum AuthorRequest {
    Inspect {
        project_id: String,
        pair_id: String,
    },
    Prepare {
        project_id: String,
        pair_id: String,
        change: AuthorChange,
    },
    Confirm {
        project_id: String,
        pair_id: String,
        confirmation_id: Uuid,
    },
    Discard {
        confirmation_id: Uuid,
    },
}
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum AuthorChange {
    Bind { name: String, email: String },
    Unbind {},
}
impl AuthorChange {
    fn proposed(&self) -> Option<(&str, &str)> {
        match self {
            Self::Bind { name, email } => Some((name, email)),
            Self::Unbind {} => None,
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum AuthorReadout {
    State(AuthorView),
    Prepared(PreparedAuthor),
    Applied(AuthorView),
    Rejected(String),
    Unknown,
    Discarded(bool),
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
struct LocalAuthor {
    name: Option<String>,
    email: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
struct Values {
    name: String,
    email: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Binding {
    id: Uuid,
    #[serde(flatten)]
    values: Values,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorView {
    repository_local: LocalAuthor,
    bound: Option<Values>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedAuthor {
    before: AuthorView,
    after: Option<Values>,
    confirmation_id: Option<Uuid>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    repository_local: LocalAuthor,
    binding: Option<Binding>,
    proposed: Option<Values>,
    changed: bool,
    review_token: Option<String>,
    online_checked: bool,
}
impl Report {
    fn view(&self) -> AuthorView {
        let display = |value: &str| {
            redact(
                &value
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(256)
                    .collect::<String>(),
            )
        };
        AuthorView {
            repository_local: LocalAuthor {
                name: self.repository_local.name.as_deref().map(display),
                email: self.repository_local.email.as_deref().map(display),
            },
            bound: self.binding.as_ref().map(|b| b.values.clone()),
        }
    }
}
struct Approval {
    id: Uuid,
    at: Instant,
    target: Target,
    engine: Engine,
    change: AuthorChange,
    report: Report,
}
#[derive(Default)]
pub(crate) struct AuthorSessions(Mutex<HashMap<String, Approval>>);

impl AppState {
    pub async fn relay_author(&self, request: AuthorRequest) -> ApiResult<AuthorReadout> {
        match self.author_request(request).await {
            Ok(data) => success(data),
            Err(error) => failure(error),
        }
    }
    async fn author_request(&self, request: AuthorRequest) -> Result<AuthorReadout, ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Reviewed VR authors require Linux.",
                false,
            ));
        }
        let mut store = self.author_sessions.0.lock().await;
        store.retain(|_, approval| approval.at.elapsed() < TTL);
        match request {
            AuthorRequest::Inspect {
                project_id,
                pair_id,
            } => {
                let target = self.handoff_target(&project_id, &pair_id).await?;
                let engine = self.handoff_engine().await?;
                self.author_capabilities(&engine, None).await?;
                let report = self.read_author(&engine, &target, None).await?;
                if self.handoff_target(&project_id, &pair_id).await? != target {
                    return Err(changed());
                }
                Ok(AuthorReadout::State(report.view()))
            }
            AuthorRequest::Prepare {
                project_id,
                pair_id,
                change,
            } => {
                let proposed = change.proposed();
                if proposed.is_some_and(|(name, email)| !valid_values(name, email)) {
                    return Err(api_error(
                        ErrorCode::InvalidArgument,
                        "Enter an author name and a valid email, each at most 256 UTF-8 bytes.",
                        false,
                    ));
                }
                let target = self.handoff_target(&project_id, &pair_id).await?;
                store.remove(&pair_id);
                if store.len() >= 16 {
                    return Err(api_error(
                        ErrorCode::Conflict,
                        "Too many open author reviews.",
                        false,
                    ));
                }
                let engine = self.handoff_engine().await?;
                self.author_capabilities(&engine, Some(operation(&change)))
                    .await?;
                let report = self.read_author(&engine, &target, proposed).await?;
                if self.handoff_target(&project_id, &pair_id).await? != target {
                    return Err(changed());
                }
                let before = report.view();
                let after = report.proposed.clone();
                let confirmation_id = report.changed.then(Uuid::new_v4);
                if let Some(id) = confirmation_id {
                    store.insert(
                        pair_id,
                        Approval {
                            id,
                            at: Instant::now(),
                            target,
                            engine,
                            change,
                            report,
                        },
                    );
                }
                Ok(AuthorReadout::Prepared(PreparedAuthor {
                    before,
                    after,
                    confirmation_id,
                }))
            }
            AuthorRequest::Confirm {
                project_id,
                pair_id,
                confirmation_id,
            } => {
                if !store
                    .get(&pair_id)
                    .is_some_and(|a| a.id == confirmation_id && a.target.project_id == project_id)
                {
                    return Ok(AuthorReadout::Rejected(
                        "Author approval has expired, was used, or belongs to another target."
                            .into(),
                    ));
                }
                let review = store.remove(&pair_id).expect("matched under lock");
                Ok(self.apply_author(review).await)
            }
            AuthorRequest::Discard { confirmation_id } => {
                let previous = store.len();
                store.retain(|_, a| a.id != confirmation_id);
                Ok(AuthorReadout::Discarded(previous != store.len()))
            }
        }
    }

    async fn apply_author(&self, a: Approval) -> AuthorReadout {
        let operation = operation(&a.change);
        let before = async {
            if self
                .handoff_target(&a.target.project_id, &a.target.pair.id)
                .await?
                != a.target
                || self.handoff_engine().await? != a.engine
            {
                return Err(changed());
            }
            self.author_capabilities(&a.engine, Some(operation)).await?;
            if a.at.elapsed() >= TTL {
                return Err(api_error(
                    ErrorCode::Conflict,
                    "Author approval expired during validation.",
                    false,
                ));
            }
            Ok(())
        }
        .await;
        if let Err(error) = before {
            return AuthorReadout::Rejected(error.message);
        }
        let token = a
            .report
            .review_token
            .as_deref()
            .expect("validated review token");
        let expected = format!("--expected-review={token}");
        let mut args = vec![
            "git",
            operation.trim_start_matches("git."),
            a.target.pair.id.as_str(),
            "--yes",
            &expected,
        ];
        let fields = field_args(a.change.proposed());
        args.extend(fields.iter().map(String::as_str));
        let result = match self.call_handoff(&a.engine, &args).await {
            Ok(value) => value,
            Err(error)
                if matches!(
                    error.code,
                    ErrorCode::Conflict
                        | ErrorCode::NotFound
                        | ErrorCode::InvalidArgument
                        | ErrorCode::SecurityBlocked
                ) =>
            {
                return AuthorReadout::Rejected(error.message)
            }
            Err(_) => return AuthorReadout::Unknown,
        };
        let confirmed = async {
            let live = self.read_author(&a.engine, &a.target, None).await?;
            if self
                .handoff_target(&a.target.project_id, &a.target.pair.id)
                .await?
                != a.target
                || live.repository_local != a.report.repository_local
            {
                return Err(changed());
            }
            if let Some(proposed) = &a.report.proposed {
                let applied: Binding =
                    serde_json::from_value(result["author"].clone()).map_err(|_| invalid())?;
                if &applied.values != proposed || live.binding.as_ref() != Some(&applied) {
                    return Err(invalid());
                }
            } else {
                let removed: Binding =
                    serde_json::from_value(result["removed"].clone()).map_err(|_| invalid())?;
                if live.binding.is_some() || a.report.binding.as_ref() != Some(&removed) {
                    return Err(invalid());
                }
            }
            Ok(live.view())
        }
        .await;
        match confirmed {
            Ok(view) => AuthorReadout::Applied(view),
            Err(_) => AuthorReadout::Unknown,
        }
    }

    async fn author_capabilities(
        &self,
        engine: &Engine,
        operation: Option<&str>,
    ) -> Result<(), ApiError> {
        let caps = self.call_handoff(engine, &["capabilities"]).await?;
        let ops = caps["commands"].as_array().ok_or_else(invalid)?;
        for (name, read_only) in
            std::iter::once(("git.author-preview", true)).chain(operation.map(|name| (name, false)))
        {
            let mut reports = ops.iter().filter(|op| op["name"] == name);
            if !reports.next().is_some_and(|report| {
                report["readOnly"] == read_only
                    && report["requiresNetwork"] == false
                    && (read_only
                        || report["argumentsSchema"]["properties"]["expectedReview"]["type"]
                            == "string")
            }) || reports.next().is_some()
            {
                return Err(api_error(ErrorCode::ProtocolMismatch,"Approved VR lacks an offline reviewed author capability. No author was changed.",false));
            }
        }
        Ok(())
    }

    async fn read_author(
        &self,
        engine: &Engine,
        target: &Target,
        proposed: Option<(&str, &str)>,
    ) -> Result<Report, ApiError> {
        let fields = field_args(proposed);
        let argv: Vec<_> = ["git", "author-preview", target.pair.id.as_str()]
            .into_iter()
            .chain(fields.iter().map(String::as_str))
            .collect();
        let value = self.call_handoff(engine, &argv).await?;
        validate_report(target, value, proposed)
    }
}

fn operation(a: &AuthorChange) -> &'static str {
    if matches!(a, AuthorChange::Bind { .. }) {
        "git.author-bind"
    } else {
        "git.author-unbind"
    }
}
fn field_args(proposed: Option<(&str, &str)>) -> Vec<String> {
    proposed
        .map(|(name, email)| vec![format!("--name={name}"), format!("--email={email}")])
        .unwrap_or_default()
}
fn valid_values(name: &str, email: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 256
        && !name.chars().any(|ch| ch.is_control() || "<>".contains(ch))
        && email.len() <= 256
        && !email
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || "<>".contains(ch))
        && email.split_once('@').is_some_and(|(left, right)| {
            !left.is_empty() && !right.is_empty() && !right.contains('@')
        })
}
fn validate_report(
    target: &Target,
    value: Value,
    proposed: Option<(&str, &str)>,
) -> Result<Report, ApiError> {
    let pair = &value["pair"];
    if pair["id"] != target.pair.id
        || pair["privateRoot"] != target.pair.private_root
        || pair["gitRoot"] != target.pair.git_root
        || pair["profileId"] != target.pair.profile_id
        || ["binding", "proposed", "reviewToken"]
            .iter()
            .any(|key| value.get(*key).is_none())
    {
        return Err(invalid());
    }
    let report: Report = serde_json::from_value(value).map_err(|_| invalid())?;
    let before = report
        .binding
        .as_ref()
        .map(|b| (b.values.name.as_str(), b.values.email.as_str()));
    let after = report
        .proposed
        .as_ref()
        .map(|b| (b.name.as_str(), b.email.as_str()));
    if report.online_checked
        || after != proposed
        || report.changed != (before != after)
        || before.is_some_and(|(name, email)| !valid_values(name, email))
        || !match (&report.review_token, report.changed) {
            (Some(token), true) => {
                token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
            }
            (None, false) => true,
            _ => false,
        }
    {
        return Err(invalid());
    }
    Ok(report)
}
fn changed() -> ApiError {
    api_error(
        ErrorCode::Conflict,
        "The registered project, Pair or approved VR changed. Review again.",
        false,
    )
}
fn invalid() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VR returned an invalid offline author review or result.",
        false,
    )
}
