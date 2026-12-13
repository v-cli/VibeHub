//! Git author, the local gh account record, and VR route bindings are separate.
use super::{api_error, failure, success, AppState};
use crate::{
    domain::ApiResult,
    error::{ApiError, ErrorCode},
    security::redact::redact,
    services::process_runner::{ProcessRequest, ProcessRunner, StreamMode},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalGitIdentity {
    pair_id: String,
    author: AuthorView,
    gh: GhView,
    remotes: Vec<RemoteView>,
    orphaned_bindings: Vec<OrphanedRoute>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthorView {
    repository_local: Author,
    binding: Option<Author>,
    differs_from_repository_local: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Author {
    name: Option<String>,
    email: Option<String>,
}

impl Author {
    fn redact(&mut self) {
        for value in [&mut self.name, &mut self.email].into_iter().flatten() {
            let safe: String = value
                .chars()
                .filter(|ch| !ch.is_control())
                .take(256)
                .collect();
            *value = redact(&safe);
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum GhView {
    Recorded { login: String },
    NotReported,
    Unavailable,
}

#[derive(Debug, Serialize)]
struct RemoteView {
    remote: String,
    fetch: Route,
    push: Route,
}

#[derive(Debug, Deserialize, Serialize)]
struct Route {
    status: RouteStatus,
    transport: String,
    account: Option<RouteAccount>,
    endpoint: Option<Endpoint>,
    #[serde(rename = "bindingId", default, skip_serializing_if = "Option::is_none")]
    binding_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Endpoint {
    host: String,
    owner: String,
    repository: String,
}

impl Endpoint {
    fn valid(&self) -> bool {
        self.host == "github.com"
            && valid_github_login(&self.owner)
            && !self.repository.is_empty()
            && self.repository.len() <= 100
            && !matches!(self.repository.as_str(), "." | "..")
            && self
                .repository
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct RouteAccount {
    alias: String,
    login: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum RouteStatus {
    Bound,
    Unbound,
    Stale,
    ConfigurationBlocked,
    UnsupportedGithubUrl,
    LegacyUnverified,
}

#[derive(Debug, Deserialize, Serialize)]
struct OrphanedRoute {
    remote: String,
    direction: RouteDirection,
    account: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum RouteDirection {
    Fetch,
    Push,
}

impl AppState {
    pub async fn diagnose_local_git_identity(&self, pair_id: &str) -> ApiResult<LocalGitIdentity> {
        if Uuid::parse_str(pair_id).is_err() {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "Choose a VibeRemote Pair.",
                false,
            ));
        }
        let args = ["git".into(), "identity-check".into(), pair_id.into()];
        // Fixed argv intentionally omits --online and any auth or credential operations.
        let result = self
            .run_advertised_vr_operation("git.identity-check", &args, true)
            .await;
        match result {
            Ok(data) => match self.parse_local_identity(pair_id, data).await {
                Ok(report) => success(report),
                Err(error) => failure(error),
            },
            Err(error) => failure(error),
        }
    }

    pub(super) async fn parse_local_identity(
        &self,
        pair_id: &str,
        data: Value,
    ) -> Result<LocalGitIdentity, ApiError> {
        let mut report = parse_report(pair_id, data)?;
        report.gh = self.local_gh_account().await;
        Ok(report)
    }

    async fn local_gh_account(&self) -> GhView {
        let Ok(binary) = self.healthy_tool_executable("gh", "An approved GitHub CLI is required.")
        else {
            return GhView::Unavailable;
        };
        if std::fs::canonicalize(&binary).ok().as_deref() != Some(binary.as_path()) {
            return GhView::Unavailable;
        }
        let mut request = ProcessRequest::new(binary, Uuid::new_v4());
        // This reads one configuration key, not `gh auth status` (which can make
        // remote requests and refresh tokens) and never `gh auth token`.
        request.args = ["config", "get", "user", "--host", "github.com"]
            .into_iter()
            .map(Into::into)
            .collect();
        request.stream_mode = StreamMode::RawText;
        request.timeout = Duration::from_secs(5);
        request.stdout_limit = 1024;
        request.stderr_limit = 4096;
        for key in [
            "HOME",
            "XDG_CONFIG_HOME",
            "GH_CONFIG_DIR",
            "USERPROFILE",
            "APPDATA",
            "SYSTEMROOT",
        ] {
            if let Some(value) = std::env::var_os(key) {
                request.env_allowlist.insert(key.into(), value);
            }
        }
        for key in [
            "GH_PROMPT_DISABLED",
            "GH_NO_UPDATE_NOTIFIER",
            "GH_NO_EXTENSION_UPDATE_NOTIFIER",
        ] {
            request.env_allowlist.insert(key.into(), "1".into());
        }
        let Ok(output) = self.process_runner.run(request, None).await else {
            return GhView::Unavailable;
        };
        let login = std::str::from_utf8(&output.stdout).ok().map(str::trim);
        match (output.exit_code, login) {
            (Some(0), Some(login)) if valid_github_login(login) => GhView::Recorded {
                login: login.into(),
            },
            (Some(0 | 1), Some("")) => GhView::NotReported,
            _ => GhView::Unavailable,
        }
    }
}

pub(super) fn valid_github_login(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 39
        && !login.starts_with('-')
        && !login.ends_with('-')
        && login
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

pub(super) fn parse_report(pair_id: &str, result: Value) -> Result<LocalGitIdentity, ApiError> {
    let invalid = || {
        api_error(
            ErrorCode::MalformedOutput,
            "VR did not return a valid offline identity report.",
            false,
        )
    };
    if result["onlineRequested"] != false || result["pair"]["id"].as_str() != Some(pair_id) {
        return Err(invalid());
    }
    let mut author: AuthorView =
        serde_json::from_value(result["author"].clone()).map_err(|_| invalid())?;
    author.repository_local.redact();
    if let Some(bound) = &mut author.binding {
        bound.redact();
    }
    let mut remotes = vec![];
    for row in result["remotes"].as_array().ok_or_else(invalid)? {
        let route = |key: &str| -> Result<Route, ApiError> {
            let data = &row[key];
            if data["authentication"]["status"] != "not-checked"
                || data["authentication"]["verified"] != false
                || data["repositoryPermissionsChecked"] != false
            {
                return Err(invalid());
            }
            let mut route: Route = serde_json::from_value(data.clone()).map_err(|_| invalid())?;
            route.transport = redact(&route.transport);
            route.endpoint = route.endpoint.filter(Endpoint::valid);
            if let Some(account) = &mut route.account {
                account.alias = redact(&account.alias);
                if !valid_github_login(&account.login) {
                    return Err(invalid());
                }
            }
            Ok(route)
        };
        let remote = row["remote"].as_str().ok_or_else(invalid)?;
        remotes.push(RemoteView {
            remote: redact(remote),
            fetch: route("fetch")?,
            push: route("push")?,
        });
    }
    let mut orphaned_bindings: Vec<OrphanedRoute> =
        serde_json::from_value(result["orphanedBindings"].clone()).map_err(|_| invalid())?;
    for row in &mut orphaned_bindings {
        row.remote = redact(&row.remote);
        row.account = redact(&row.account);
    }
    Ok(LocalGitIdentity {
        pair_id: pair_id.into(),
        author,
        gh: GhView::Unavailable,
        remotes,
        orphaned_bindings,
    })
}
