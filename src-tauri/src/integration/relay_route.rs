//! Offline review of one directional route; only bind confirmation may authorize
//! GitHub.com subject verification. Unlink and readback remain offline.
use super::{
    api_error, failure, local_git_identity,
    relay_handoff::{Engine, Target},
    success, ApiResult, AppState, ErrorCode, LocalGitIdentity,
};
use crate::error::ApiError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Fetch,
    Push,
}
impl Direction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Fetch => "fetch",
            Self::Push => "push",
        }
    }
    fn other(self) -> &'static str {
        match self {
            Self::Fetch => "push",
            Self::Push => "fetch",
        }
    }
}
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RouteRequest {
    Preview {
        project_id: String,
        pair_id: String,
        remote: String,
        direction: Direction,
        account: Option<String>,
        migration: Option<MigrationGuard>,
    },
    ConfirmUnbind {
        project_id: String,
        pair_id: String,
        confirmation_id: Uuid,
    },
    ConfirmBind {
        project_id: String,
        pair_id: String,
        confirmation_id: Uuid,
        verify_online: bool,
    },
    Discard {
        confirmation_id: Uuid,
    },
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MigrationGuard {
    binding_id: Uuid,
    from_alias: String,
    from_subject: String,
    to_subject: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum RouteReadout {
    Preview(Box<RoutePreview>),
    Bound(LocalGitIdentity),
    Unbound(LocalGitIdentity),
    Rejected(String),
    Unknown,
    Discarded(bool),
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutePreview {
    before: LocalGitIdentity,
    proposed: Option<Subject>,
    changed: bool,
    requires_online_verification: bool,
    confirmation_id: Option<Uuid>,
    unavailable_reason: Option<String>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
struct Subject {
    alias: String,
    login: String,
    subject: String,
}
struct Approval {
    id: Uuid,
    at: Instant,
    target: Target,
    engine: Engine,
    remote: String,
    direction: Direction,
    token: String,
    before: Value,
    bind: Option<BindApproval>,
}
struct BindApproval {
    subject: Subject,
    gh: Engine,
}
#[derive(Clone, Copy)]
enum RouteCapability {
    Preview,
    Bind,
    Unbind,
}
#[derive(Default)]
pub(crate) struct RouteSessions(Mutex<HashMap<String, Approval>>);
const TTL: Duration = Duration::from_secs(300);

impl AppState {
    pub async fn relay_route(&self, request: RouteRequest) -> ApiResult<RouteReadout> {
        match self.route_request(request).await {
            Ok(v) => success(v),
            Err(e) => failure(e),
        }
    }
    async fn route_request(&self, request: RouteRequest) -> Result<RouteReadout, ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Reviewed remote routes require Linux.",
                false,
            ));
        }
        let mut store = self.route_sessions.0.lock().await;
        store.retain(|_, approval| approval.at.elapsed() < TTL);
        match request {
            RouteRequest::Preview {
                project_id,
                pair_id,
                remote,
                direction,
                account,
                migration,
            } => {
                if !selector(&remote)
                    || account.as_deref().is_some_and(|a| !selector(a))
                    || migration.as_ref().is_some_and(|guard| {
                        !selector(&guard.from_alias)
                            || subject_id(&guard.from_subject).is_none()
                            || subject_id(&guard.to_subject).is_none()
                            || guard.from_subject == guard.to_subject
                            || account.as_deref().is_none_or(|a| a == guard.from_alias)
                    })
                {
                    return Err(api_error(
                        ErrorCode::InvalidArgument,
                        "Select a valid Remote and service account.",
                        false,
                    ));
                }
                let target = self.handoff_target(&project_id, &pair_id).await?;
                store.remove(&pair_id);
                let engine = self.handoff_engine().await?;
                self.route_capabilities(&engine, RouteCapability::Preview)
                    .await?;
                let data = self
                    .read_route(&target, &engine, &remote, direction, account.as_deref())
                    .await?;
                if self.handoff_target(&project_id, &pair_id).await? != target {
                    return Err(stale());
                }
                let changed = data["changed"].as_bool().ok_or_else(invalid)?;
                let requires_online_verification = account.is_some() && changed;
                let proposed: Option<Subject> =
                    serde_json::from_value(data["proposed"].clone()).map_err(|_| invalid())?;
                if proposed.as_ref().map(|item| item.alias.as_str()) != account.as_deref()
                    || proposed.as_ref().is_some_and(|s| {
                        !local_git_identity::valid_github_login(&s.login)
                            || subject_id(&s.subject).is_none()
                    })
                {
                    return Err(invalid());
                }
                if let Some(guard) = migration {
                    let route = &remote_row(&data["before"], &remote)?[direction.as_str()];
                    if !changed || !migration_matches(&guard, route, proposed.as_ref()) {
                        return Err(api_error(ErrorCode::Conflict, "The source binding or target account changed. Inspect the directions and build a new migration draft.", false));
                    }
                }
                let before = local_git_identity::parse_report(&pair_id, data["before"].clone())?;
                let mut unavailable_reason = None;
                let bind = if requires_online_verification {
                    match self.route_bind_gh(&engine).await {
                        Ok(gh) => Some(BindApproval {
                            subject: proposed.clone().ok_or_else(invalid)?,
                            gh,
                        }),
                        Err(e) => {
                            unavailable_reason = Some(e.message);
                            None
                        }
                    }
                } else {
                    None
                };
                let confirmation_id = if changed && (account.is_none() || bind.is_some()) {
                    if bind.is_none() {
                        self.route_capabilities(&engine, RouteCapability::Unbind)
                            .await?;
                    }
                    if store.len() >= 16 {
                        return Err(api_error(
                            ErrorCode::Conflict,
                            "Too many open route reviews.",
                            false,
                        ));
                    }
                    let id = Uuid::new_v4();
                    store.insert(
                        pair_id,
                        Approval {
                            id,
                            at: Instant::now(),
                            target,
                            engine,
                            remote,
                            direction,
                            token: data["reviewToken"].as_str().ok_or_else(invalid)?.into(),
                            before: data["before"].clone(),
                            bind,
                        },
                    );
                    Some(id)
                } else {
                    None
                };
                Ok(RouteReadout::Preview(Box::new(RoutePreview {
                    before,
                    proposed,
                    changed,
                    requires_online_verification,
                    confirmation_id,
                    unavailable_reason,
                })))
            }
            RouteRequest::ConfirmUnbind {
                project_id,
                pair_id,
                confirmation_id,
            } => Ok(self
                .confirm_route(&mut store, &project_id, &pair_id, confirmation_id, false)
                .await),
            RouteRequest::ConfirmBind {
                project_id,
                pair_id,
                confirmation_id,
                verify_online,
            } => {
                if !verify_online {
                    return Ok(RouteReadout::Rejected(
                        "GitHub.com verification requires explicit consent. No route was changed."
                            .into(),
                    ));
                }
                Ok(self
                    .confirm_route(&mut store, &project_id, &pair_id, confirmation_id, true)
                    .await)
            }
            RouteRequest::Discard { confirmation_id } => {
                let len = store.len();
                store.retain(|_, a| a.id != confirmation_id);
                Ok(RouteReadout::Discarded(store.len() != len))
            }
        }
    }
    async fn confirm_route(
        &self,
        store: &mut HashMap<String, Approval>,
        project_id: &str,
        pair_id: &str,
        id: Uuid,
        bind: bool,
    ) -> RouteReadout {
        if !store.get(pair_id).is_some_and(|a| {
            a.id == id && a.target.project_id == project_id && a.bind.is_some() == bind
        }) {
            return RouteReadout::Rejected(
                "Route approval expired, was used, or belongs to a different action or target."
                    .into(),
            );
        }
        let approval = store.remove(pair_id).expect("checked under lock");
        self.apply_route(approval).await
    }
    async fn route_bind_gh(&self, engine: &Engine) -> Result<Engine, ApiError> {
        self.route_capabilities(engine, RouteCapability::Bind)
            .await?;
        self.reviewed_gh_engine().await
    }
    async fn route_capabilities(
        &self,
        engine: &Engine,
        capability: RouteCapability,
    ) -> Result<(), ApiError> {
        let caps = self.call_handoff(engine, &["capabilities"]).await?;
        if route_capable(&caps, capability) {
            return Ok(());
        }
        Err(api_error(
            ErrorCode::ProtocolMismatch,
            "Approved VR lacks the required reviewed route capability. No route was changed.",
            false,
        ))
    }
    async fn read_route(
        &self,
        target: &Target,
        engine: &Engine,
        remote: &str,
        direction: Direction,
        account: Option<&str>,
    ) -> Result<Value, ApiError> {
        let remote_arg = format!("--remote={remote}");
        let direction_arg = format!("--direction={}", direction.as_str());
        let account_arg = account.map(|alias| format!("--account={alias}"));
        let mut argv = vec![
            "git",
            "identity-preview",
            target.pair.id.as_str(),
            &remote_arg,
            &direction_arg,
        ];
        argv.extend(account_arg.as_deref());
        let value = self.call_handoff(engine, &argv).await?;
        let before = &value["before"];
        let current = remote_row(before, remote)?;
        let changed = value["changed"].as_bool().ok_or_else(invalid)?;
        if value["remote"] != remote
            || value["direction"] != direction.as_str()
            || value["requiresOnlineVerification"] != (account.is_some() && changed)
            || value["permissionsChecked"] != false
            || before["pair"]["id"] != target.pair.id
            || before["pair"]["privateRoot"] != target.pair.private_root
            || before["pair"]["gitRoot"] != target.pair.git_root
            || before["pair"]["profileId"] != target.pair.profile_id
            || !value.get("reviewToken").is_some_and(|token| {
                if changed {
                    token
                        .as_str()
                        .is_some_and(|v| v.len() == 64 && v.bytes().all(|c| c.is_ascii_hexdigit()))
                } else {
                    token.is_null()
                }
            })
            || ["fetch", "push"].iter().any(|key| {
                !current[*key]["endpointHash"].is_string()
                    || current[*key].get("bindingId").is_none()
            })
            || (account.is_none() && changed == current[direction.as_str()]["bindingId"].is_null())
        {
            return Err(invalid());
        }
        Ok(value)
    }
    async fn apply_route(&self, a: Approval) -> RouteReadout {
        let check = async {
            if self
                .handoff_target(&a.target.project_id, &a.target.pair.id)
                .await?
                != a.target
                || self.handoff_engine().await? != a.engine
            {
                return Err(stale());
            }
            self.route_capabilities(&a.engine, RouteCapability::Preview)
                .await?;
            if let Some(bind) = &a.bind {
                if self.route_bind_gh(&a.engine).await? != bind.gh {
                    return Err(stale());
                }
            } else {
                self.route_capabilities(&a.engine, RouteCapability::Unbind)
                    .await?;
            }
            if self.handoff_engine().await? != a.engine
                || self.relay_project_root(&a.target.project_id)? != a.target.root
                || a.at.elapsed() >= TTL
            {
                return Err(stale());
            }
            a.target.check_directories()?;
            Ok(())
        }
        .await;
        if let Err(e) = check {
            return RouteReadout::Rejected(e.message);
        }
        let remote = format!("--remote={}", a.remote);
        let direction = format!("--direction={}", a.direction.as_str());
        let token = format!("--expected-review={}", a.token);
        let mut argv = vec![
            "git",
            if a.bind.is_some() {
                "identity-bind"
            } else {
                "identity-unbind"
            },
            a.target.pair.id.as_str(),
            &remote,
            &direction,
            &token,
            "--yes",
        ];
        let account;
        let gh;
        if let Some(bind) = &a.bind {
            account = format!("--account={}", bind.subject.alias);
            gh = format!("--expected-gh-path={}", bind.gh.binary.display());
            argv.extend([account.as_str(), gh.as_str(), "--verify-online"]);
        }
        let result = match self.call_handoff(&a.engine, &argv).await {
            Ok(v) => v,
            Err(e)
                if matches!(
                    e.code,
                    ErrorCode::Conflict
                        | ErrorCode::NotFound
                        | ErrorCode::InvalidArgument
                        | ErrorCode::SecurityBlocked
                        | ErrorCode::DependencyMissing
                ) =>
            {
                return RouteReadout::Rejected(e.message)
            }
            Err(_) => return RouteReadout::Unknown,
        };
        let readback = async {
            let old = remote_row(&a.before, &a.remote)?;
            let selected = a.direction.as_str();
            let binding = check_apply_receipt(&a, &result, &old[selected])?;
            if self.handoff_engine().await? != a.engine {
                return Err(stale());
            }
            let report = self
                .read_route(
                    &a.target,
                    &a.engine,
                    &a.remote,
                    a.direction,
                    a.bind.as_ref().map(|bind| bind.subject.alias.as_str()),
                )
                .await?;
            let after = &report["before"];
            let live = remote_row(after, &a.remote)?;
            let route = &live[selected];
            if report["changed"] != false
                || route["bindingId"].as_str() != binding
                || match &a.bind {
                    Some(bind) => {
                        route["status"] != "bound"
                            || !account_matches(&route["account"], &bind.subject)
                    }
                    None => !route["bindingId"].is_null() || !route["account"].is_null(),
                }
                || route["endpointHash"] != old[selected]["endpointHash"]
                || route["endpoint"] != old[selected]["endpoint"]
                || live[a.direction.other()] != old[a.direction.other()]
                || after["author"] != a.before["author"]
                || after["orphanedBindings"] != a.before["orphanedBindings"]
                || self
                    .handoff_target(&a.target.project_id, &a.target.pair.id)
                    .await?
                    != a.target
            {
                return Err(invalid());
            }
            local_git_identity::parse_report(&a.target.pair.id, after.clone())
        }
        .await;
        match readback {
            Ok(v) if a.bind.is_some() => RouteReadout::Bound(v),
            Ok(v) => RouteReadout::Unbound(v),
            Err(_) => RouteReadout::Unknown,
        }
    }
}
fn route_capable(caps: &Value, capability: RouteCapability) -> bool {
    let Some(ops) = caps["commands"].as_array() else {
        return false;
    };
    let (name, read_only) = match capability {
        RouteCapability::Preview => ("git.identity-preview", true),
        RouteCapability::Bind => ("git.identity-bind", false),
        RouteCapability::Unbind => ("git.identity-unbind", false),
    };
    let mut matches = ops.iter().filter(|op| op["name"] == name);
    let Some(op) = matches.next() else {
        return false;
    };
    if matches.next().is_some() || op["readOnly"] != read_only || op["requiresNetwork"] != false {
        return false;
    }
    let schema = &op["argumentsSchema"];
    let props = &schema["properties"];
    match capability {
        RouteCapability::Preview => {
            op["mayRequireNetwork"].is_null() || op["mayRequireNetwork"] == false
        }
        RouteCapability::Unbind => {
            props["expectedReview"]["type"] == "string"
                && (op["mayRequireNetwork"].is_null() || op["mayRequireNetwork"] == false)
        }
        RouteCapability::Bind => {
            let dependent = &schema["dependentSchemas"];
            op["mayRequireNetwork"] == true
                && props["expectedReview"]["type"] == "string"
                && props["account"]["type"] == "string"
                && props["verifyOnline"]["const"] == true
                && props["expectedGhPath"]["type"] == "string"
                && props["yes"]["const"] == true
                && dependent["expectedReview"]["properties"]["direction"]["enum"]
                    == json!(["fetch", "push"])
                && ["account", "direction", "verifyOnline"]
                    .into_iter()
                    .all(|arg| requires(&dependent["expectedReview"], arg))
                && requires(&dependent["verifyOnline"], "expectedReview")
                && requires(&dependent["expectedGhPath"], "expectedReview")
        }
    }
}
fn requires(schema: &Value, arg: &str) -> bool {
    schema["required"]
        .as_array()
        .is_some_and(|args| args.iter().any(|v| v == arg))
}
fn account_matches(account: &Value, subject: &Subject) -> bool {
    account["provider"] == "github"
        && account["host"] == "github.com"
        && account["alias"] == subject.alias
        && account["login"] == subject.login
        && account["githubId"].as_u64() == subject.subject.parse::<u64>().ok()
}
fn check_apply_receipt<'a>(
    a: &Approval,
    result: &'a Value,
    old: &Value,
) -> Result<Option<&'a str>, ApiError> {
    let Some(bind) = &a.bind else {
        return if result["removed"] == 1
            && result["pairId"] == a.target.pair.id
            && result["remote"] == a.remote
        {
            Ok(None)
        } else {
            Err(invalid())
        };
    };
    let Some([route]) = result["bindings"].as_array().map(Vec::as_slice) else {
        return Err(invalid());
    };
    let id = route["id"]
        .as_str()
        .filter(|id| Uuid::parse_str(id).is_ok())
        .ok_or_else(invalid)?;
    let endpoint = &old["endpoint"];
    if result["authenticationVerified"] != true
        || result["repositoryPermissionsChecked"] != false
        || !result["authenticatedLogin"]
            .as_str()
            .is_some_and(local_git_identity::valid_github_login)
        || !account_matches(&result["account"], &bind.subject)
        || result["account"]["ghPath"].as_str() != bind.gh.binary.to_str()
        || route["pairId"] != a.target.pair.id
        || route["gitRoot"] != a.target.pair.git_root
        || route["remote"] != a.remote
        || route["direction"] != a.direction.as_str()
        || route["account"] != bind.subject.alias
        || route["githubId"] != result["account"]["githubId"]
        || route["endpointHash"] != old["endpointHash"]
        || endpoint["host"] != "github.com"
        || route["owner"] != endpoint["owner"]
        || route["repository"] != endpoint["repository"]
        || old["bindingId"] == id
    {
        return Err(invalid());
    }
    Ok(Some(id))
}
fn subject_id(value: &str) -> Option<u64> {
    let id = value.parse::<u64>().ok()?;
    (id != 0 && id.to_string() == value).then_some(id)
}
fn migration_matches(guard: &MigrationGuard, route: &Value, proposed: Option<&Subject>) -> bool {
    route["status"] == "bound"
        && route["bindingId"] == guard.binding_id.to_string()
        && route["account"]["alias"] == guard.from_alias
        && route["account"]["githubId"].as_u64() == subject_id(&guard.from_subject)
        && proposed.is_some_and(|item| item.subject == guard.to_subject)
}
fn remote_row<'a>(before: &'a Value, remote: &str) -> Result<&'a Value, ApiError> {
    let Some([row]) = before["remotes"].as_array().map(Vec::as_slice) else {
        return Err(invalid());
    };
    if row["remote"] != remote {
        return Err(invalid());
    }
    Ok(row)
}
fn selector(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 80
        && !v.starts_with('-')
        && !matches!(v, "." | "..")
        && Uuid::parse_str(v).is_err()
        && v.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}
fn invalid() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VR returned an invalid offline directional route report.",
        false,
    )
}
fn stale() -> ApiError {
    api_error(
        ErrorCode::Conflict,
        "Project, Pair, or review changed. Inspect and review again.",
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bind_confirmation_accepts_explicit_network_consent() {
        for request in [
            json!({"kind":"confirm-bind","projectId":"p","pairId":"v","confirmationId":Uuid::nil()}),
            json!({"kind":"confirm-unbind","projectId":"p","pairId":"v","confirmationId":Uuid::nil(),"verifyOnline":true}),
            json!({"kind":"preview","projectId":"p","pairId":"v","remote":"origin","direction":"both"}),
            json!({"kind":"preview","projectId":"p","pairId":"v","remote":"origin","direction":"push","argv":["--online"]}),
        ] {
            assert!(serde_json::from_value::<RouteRequest>(request).is_err());
        }
        assert!(serde_json::from_value::<RouteRequest>(json!({"kind":"preview","projectId":"p","pairId":"v","remote":"origin","direction":"push","account":"work"})).is_ok());
        assert!(matches!(
            serde_json::from_value::<RouteRequest>(
                json!({"kind":"confirm-bind","projectId":"p","pairId":"v","confirmationId":Uuid::nil(),"verifyOnline":true})
            ),
            Ok(RouteRequest::ConfirmBind {
                verify_online: true,
                ..
            })
        ));
        assert!(serde_json::from_value::<RouteRequest>(json!({"kind":"confirm-bind","projectId":"p","pairId":"v","confirmationId":Uuid::nil(),"verifyOnline":true,"direction":"fetch"})).is_err());
    }

    #[test]
    fn migration_guard_requires_the_original_live_binding_and_exact_subjects() {
        let guard = MigrationGuard {
            binding_id: Uuid::new_v4(),
            from_alias: "old".into(),
            from_subject: "101".into(),
            to_subject: "202".into(),
        };
        let mut route = json!({"bindingId":guard.binding_id,"status":"bound","account":{"alias":"old","githubId":101}});
        let mut to = Subject {
            alias: "new".into(),
            login: "fixture-new".into(),
            subject: "202".into(),
        };
        assert!(migration_matches(&guard, &route, Some(&to)));
        to.subject = "303".into();
        assert!(!migration_matches(&guard, &route, Some(&to)));
        to.subject = "202".into();
        for (field, value) in [
            ("status", json!("stale")),
            ("bindingId", json!(Uuid::new_v4())),
            ("account", json!({"alias":"old","githubId":404})),
        ] {
            let original = std::mem::replace(&mut route[field], value);
            assert!(!migration_matches(&guard, &route, Some(&to)));
            route[field] = original;
        }
    }

    #[test]
    fn bind_gate_requires_guarded_online_review_and_rejects_duplicate_declarations() {
        let bind = json!({"name":"git.identity-bind","readOnly":false,"requiresNetwork":false,"mayRequireNetwork":true,
            "argumentsSchema":{"properties":{"account":{"type":"string"},"expectedReview":{"type":"string"},"expectedGhPath":{"type":"string"},"verifyOnline":{"const":true},"yes":{"const":true}},
            "dependentSchemas":{"expectedReview":{"required":["account","direction","verifyOnline"],"properties":{"direction":{"enum":["fetch","push"]}}},"verifyOnline":{"required":["expectedReview"]},"expectedGhPath":{"required":["expectedReview"]}}}});
        let capable = |ops| route_capable(&json!({"commands":ops}), RouteCapability::Bind);
        assert!(capable(vec![bind.clone()]));
        assert!(!capable(vec![bind.clone(), bind.clone()]));
        for key in ["expectedGhPath", "verifyOnline", "expectedReview"] {
            let mut legacy = bind.clone();
            legacy["argumentsSchema"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove(key);
            assert!(!capable(vec![legacy]));
        }
    }
}
