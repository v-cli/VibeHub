use super::{api_error, failure, success, AppState};
use crate::domain::ApiResult;
use crate::error::{ApiError, ErrorCode};
use crate::services::workbench::{
    ExcludeApplied, ExcludeScope, PendingExclude, PrepareExclude, PrepareRelayExclude,
    PreparedExclude, RelayExcludeTarget, ScopedExcludeReview, VrExcludePreview, VrProfile,
};
use serde_json::json;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use uuid::Uuid;

impl AppState {
    pub async fn prepare_vr_exclude(&self, request: PrepareExclude) -> ApiResult<PreparedExclude> {
        match self.prepare_exclude(request, None).await {
            Ok(result) => success(result),
            Err(error) => failure(error),
        }
    }

    pub async fn prepare_relay_exclude(
        &self,
        input: PrepareRelayExclude,
    ) -> ApiResult<PreparedExclude> {
        let request = PrepareExclude {
            pair_id: input.pair_id,
            exclude: input.exclude,
            scope: ExcludeScope::CurrentPair,
            profile_name: Some(input.profile_name),
        };
        match self.prepare_exclude(request, Some(input.project_id)).await {
            Ok(result) => success(result),
            Err(error) => failure(error),
        }
    }

    async fn relay_exclude_target(
        &self,
        project_id: &str,
        pair_id: &str,
    ) -> Result<RelayExcludeTarget, ApiError> {
        let root = self.relay_project_root(project_id)?;
        let pair = self.relay_selected_pair(project_id, pair_id).await?;
        if self.relay_project_root(project_id)? != root {
            return Err(target_changed());
        }
        Ok(RelayExcludeTarget {
            project_id: project_id.into(),
            root,
            pair,
        })
    }

    async fn validate_relay_exclude_target(
        &self,
        target: &RelayExcludeTarget,
    ) -> Result<(), ApiError> {
        let checked = self
            .relay_exclude_target(&target.project_id, &target.pair.id)
            .await
            .map_err(|_| target_changed())?;
        if checked.root != target.root || checked.pair != target.pair {
            return Err(target_changed());
        }
        Ok(())
    }

    async fn prepare_exclude(
        &self,
        request: PrepareExclude,
        project_id: Option<String>,
    ) -> Result<PreparedExclude, ApiError> {
        // The GUI write workflow is only validated on Linux for now.
        if !cfg!(target_os = "linux") {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Profile editing in VibeHub is only enabled on Linux.",
                false,
            ));
        }
        validate_request(&request)?;
        let relay_target = match project_id {
            Some(id) => Some(self.relay_exclude_target(&id, &request.pair_id).await?),
            None => None,
        };
        let (executable, fingerprint) = self.exclude_executable(relay_target.is_some()).await?;
        let tool_version = self.require_exclude_capabilities(&executable).await?;
        let data = self
            .run_vr2(
                &executable,
                &exclude_args("preview-exclude", &request),
                &Uuid::new_v4().to_string(),
            )
            .await?;
        let review: ScopedExcludeReview =
            serde_json::from_value(data).map_err(|_| invalid_review())?;
        let expected_target = match &request.scope {
            ExcludeScope::CurrentPair => {
                json!({"scope":"current-pair","profileName":request.profile_name})
            }
            ExcludeScope::SharedProfile => json!({"scope":"shared-profile"}),
        };
        let ids: BTreeSet<_> = review
            .preview
            .referenced_by
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        let mut expected_rules = review.preview.profile.rules.clone();
        if review.preview.changed {
            expected_rules.exclude.push(request.exclude.clone());
        }
        if review.target != expected_target
            || review.preview.pair_id != request.pair_id
            || ids.len() != review.preview.referenced_by.len()
            || !ids.contains(request.pair_id.as_str())
            || review.preview.proposed_rules != expected_rules
        {
            return Err(invalid_review());
        }
        if let Some(target) = &relay_target {
            self.validate_relay_exclude_target(target).await?;
        }
        let confirmation_id = match (review.preview.changed, review.review_token) {
            (false, None) => None,
            (true, Some(token))
                if token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
            {
                Some(
                    self.exclude_confirmations
                        .issue(PendingExclude {
                            relay_target,
                            request,
                            executable,
                            fingerprint,
                            tool_version,
                            review_token: token,
                            preview: review.preview.clone(),
                        })
                        .ok_or_else(|| {
                            api_error(
                                ErrorCode::Conflict,
                                "Too many open reviews; wait for them to expire.",
                                false,
                            )
                        })?,
                )
            }
            _ => return Err(invalid_review()),
        };
        Ok(PreparedExclude {
            preview: review.preview,
            confirmation_id,
        })
    }

    pub fn discard_vr_exclude(&self, confirmation_id: Uuid) -> ApiResult<bool> {
        success(
            self.exclude_confirmations
                .consume(confirmation_id)
                .is_some(),
        )
    }

    pub async fn apply_vr_exclude(&self, confirmation_id: Uuid) -> ApiResult<VrProfile> {
        match self.apply_exclude(confirmation_id).await {
            Ok(profile) => success(profile),
            Err(error) => failure(error),
        }
    }

    async fn apply_exclude(&self, confirmation_id: Uuid) -> Result<VrProfile, ApiError> {
        let pending = self
            .exclude_confirmations
            .consume(confirmation_id)
            .ok_or_else(|| {
                api_error(
                    ErrorCode::Conflict,
                    "This confirmation is expired or already used. Preview again.",
                    false,
                )
            })?;
        let (executable, fingerprint) = self
            .exclude_executable(pending.relay_target.is_some())
            .await?;
        if executable != pending.executable || fingerprint != pending.fingerprint {
            return Err(api_error(
                ErrorCode::Conflict,
                "The VibeRemote executable changed; preview again.",
                false,
            ));
        }
        if self.require_exclude_capabilities(&executable).await? != pending.tool_version {
            return Err(api_error(
                ErrorCode::Conflict,
                "The VibeRemote version changed; preview again.",
                false,
            ));
        }
        if let Some(target) = &pending.relay_target {
            self.validate_relay_exclude_target(target).await?;
        }
        let mut args = exclude_args("apply-exclude", &pending.request);
        args.extend([
            format!("--expected-review={}", pending.review_token).into(),
            "--yes".into(),
        ]);
        let data = self
            .run_vr2(&executable, &args, &Uuid::new_v4().to_string())
            .await
            .map_err(|error| {
                if matches!(
                    error.code,
                    ErrorCode::Conflict
                        | ErrorCode::InvalidArgument
                        | ErrorCode::SecurityBlocked
                        | ErrorCode::NotFound
                ) {
                    error
                } else {
                    uncertain()
                }
            })?;
        let applied: ExcludeApplied = serde_json::from_value(data).map_err(|_| uncertain())?;
        let pair = &pending.request.pair_id;
        let expected: BTreeSet<&str> = match &pending.request.scope {
            ExcludeScope::CurrentPair => [pair.as_str()].into_iter().collect(),
            ExcludeScope::SharedProfile => pending
                .preview
                .referenced_by
                .iter()
                .map(|p| p.id.as_str())
                .collect(),
        };
        let affected: BTreeSet<&str> = applied
            .affected_pair_ids
            .iter()
            .map(String::as_str)
            .collect();
        let correct_profile = match &pending.request.scope {
            ExcludeScope::CurrentPair => {
                applied.profile.id != pending.preview.profile.id
                    && Some(applied.profile.name.as_str())
                        == pending.request.profile_name.as_deref()
                    && applied.profile.version == 1
            }
            ExcludeScope::SharedProfile => {
                applied.profile.id == pending.preview.profile.id
                    && applied.profile.name == pending.preview.profile.name
                    && pending.preview.profile.version.checked_add(1)
                        == Some(applied.profile.version)
            }
        };
        if applied.pair_id != *pair
            || applied.project_files_changed
            || !correct_profile
            || applied.profile.rules != pending.preview.proposed_rules
            || affected != expected
            || affected.len() != applied.affected_pair_ids.len()
        {
            return Err(uncertain());
        }
        // The unscoped preview reads the new profile and all references from
        // one store snapshot. Separate Pair/profile queries could straddle a write.
        let data = self
            .run_vr2(
                &executable,
                &[
                    "profile".into(),
                    "preview-exclude".into(),
                    format!("--pair={pair}").into(),
                    format!("--exclude={}", pending.request.exclude).into(),
                ],
                &Uuid::new_v4().to_string(),
            )
            .await
            .map_err(|_| uncertain())?;
        let readback: VrExcludePreview = serde_json::from_value(data).map_err(|_| uncertain())?;
        let bound: BTreeSet<_> = readback
            .referenced_by
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        if readback.pair_id != *pair
            || readback.changed
            || bound != expected
            || bound.len() != readback.referenced_by.len()
            || readback.profile != applied.profile
        {
            return Err(uncertain());
        }
        Ok(readback.profile)
    }

    async fn exclude_executable(&self, relay: bool) -> Result<(PathBuf, blake3::Hash), ApiError> {
        let approved = if relay {
            self.relay_vr_binary()?
        } else {
            self.vr_executable().await?
        };
        tauri::async_runtime::spawn_blocking(move || {
            const LIMIT: u64 = 256 * 1024 * 1024;
            let unavailable = || {
                api_error(
                    ErrorCode::DependencyMissing,
                    "Cannot verify the approved VibeRemote executable.",
                    false,
                )
            };
            let canonical = std::fs::canonicalize(&approved).map_err(|_| unavailable())?;
            if canonical != approved || !canonical.is_file() {
                return Err(unavailable());
            }
            let file = std::fs::File::open(&canonical).map_err(|_| unavailable())?;
            let size = file.metadata().map_err(|_| unavailable())?.len();
            if size > LIMIT || size == 0 {
                return Err(unavailable());
            }
            let mut hasher = blake3::Hasher::new();
            hasher
                .update_reader(file.take(LIMIT + 1))
                .map_err(|_| unavailable())?;
            Ok((canonical, hasher.finalize()))
        })
        .await
        .map_err(|_| {
            api_error(
                ErrorCode::InternalError,
                "VibeRemote verification worker failed.",
                false,
            )
        })?
    }

    async fn require_exclude_capabilities(&self, executable: &Path) -> Result<String, ApiError> {
        let caps = self
            .run_vr2(
                executable,
                &["capabilities".into()],
                &Uuid::new_v4().to_string(),
            )
            .await?;
        let has = |operation, read_only| {
            caps["commands"].as_array().is_some_and(|commands| {
                let mut matches = commands
                    .iter()
                    .filter(|item| item["name"].as_str() == Some(operation));
                matches.next().is_some_and(|item| {
                    item["readOnly"].as_bool() == Some(read_only)
                        && item["requiresNetwork"].as_bool() == Some(false)
                }) && matches.next().is_none()
            })
        };
        if !has("profile.preview-exclude", true) || !has("profile.apply-exclude", false) {
            return Err(api_error(ErrorCode::ProtocolMismatch, "Installed VibeRemote does not support reviewed exclude changes. Use read-only preview or check CLI Tools.", false));
        }
        caps["toolVersion"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .ok_or_else(invalid_review)
    }
}

pub(super) fn valid_exclude(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 1025 && !value.chars().any(char::is_control)
}

fn validate_request(request: &PrepareExclude) -> Result<(), ApiError> {
    let valid_profile_name = match (&request.scope, &request.profile_name) {
        (ExcludeScope::CurrentPair, Some(name)) => {
            !name.is_empty() && name.len() <= 80 && !name.chars().any(char::is_control)
        }
        (ExcludeScope::SharedProfile, None) => true,
        _ => false,
    };
    if Uuid::parse_str(&request.pair_id).is_err()
        || !valid_exclude(&request.exclude)
        || !valid_profile_name
    {
        return Err(api_error(
            ErrorCode::InvalidArgument,
            "Choose a VR Pair, one exclude glob and a valid target scope.",
            false,
        ));
    }
    Ok(())
}

fn exclude_args(command: &str, request: &PrepareExclude) -> Vec<OsString> {
    let scope = match request.scope {
        ExcludeScope::CurrentPair => "current-pair",
        ExcludeScope::SharedProfile => "shared-profile",
    };
    let mut args = vec![
        "profile".into(),
        command.into(),
        format!("--pair={}", request.pair_id).into(),
        format!("--exclude={}", request.exclude).into(),
        format!("--scope={scope}").into(),
    ];
    if let Some(name) = &request.profile_name {
        args.push(format!("--profile-name={name}").into());
    }
    args
}

fn invalid_review() -> ApiError {
    api_error(
        ErrorCode::MalformedOutput,
        "VibeRemote returned a different or invalid exclude review.",
        false,
    )
}

fn target_changed() -> ApiError {
    api_error(ErrorCode::Conflict, "The registered project or selected VR Pair changed. No exclusion was applied by this request.", false)
}

fn uncertain() -> ApiError {
    api_error(ErrorCode::IoError, "Could not verify the exclude change. It may already be saved. Check the current Pair and profile before trying again.", false)
}
