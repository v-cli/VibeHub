use super::{
    api_error, failure, invalid_report, parse_preview, safe_relative, success, vv_preview_error,
    AppState, VvSavePreview,
};
use crate::{
    adapters::protocol::parse_capabilities,
    domain::ApiResult,
    error::{ApiError, ErrorCode},
    services::snapshot_catalog::{verify_saved, ExpectedSave},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveReview {
    preview: VvSavePreview,
    message: String,
    reviewed_files: Vec<ReviewedFile>,
    confirmation_id: Uuid,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReviewedFile {
    path: String,
    bytes: u64,
    executable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewReply {
    preview: Value,
    review_token: String,
    message: String,
    reviewed_files: Vec<ReviewedFile>,
}

#[derive(Debug, Serialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SaveOutcome {
    NotSaved {
        message: &'static str,
    },
    Saved {
        archive_path: PathBuf,
    },
    Partial {
        archive_path: PathBuf,
        stage: SaveStage,
        index_updated: bool,
    },
    Uncertain {
        archive_path: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SaveStage {
    Index,
    #[serde(rename = "VERSION")]
    Version,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplyReply {
    archive_path: PathBuf,
    tag: String,
    index_updated: bool,
    version_updated: bool,
    hooks_run: bool,
    cloud_copied: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PartialReply {
    archive_path: PathBuf,
    stage: SaveStage,
    archive_published: bool,
    index_updated: bool,
    version_updated: bool,
}

struct Pending {
    project_id: String,
    root: PathBuf,
    binary: PathBuf,
    fingerprint: blake3::Hash,
    tool_version: String,
    token: String,
    tag: String,
    message: String,
    directory: PathBuf,
    files: u64,
    bytes: u64,
}

#[derive(Default)]
pub(crate) struct SaveConfirmations(Mutex<HashMap<Uuid, (Instant, Pending)>>);

impl SaveConfirmations {
    fn issue(&self, pending: Pending) -> Option<Uuid> {
        let now = Instant::now();
        let mut entries = self.0.lock().expect("VV confirmations lock");
        entries.retain(|_, (expires, old)| *expires > now && old.project_id != pending.project_id);
        if entries.len() >= 16 {
            return None;
        }
        let id = Uuid::new_v4();
        entries.insert(id, (now + Duration::from_secs(300), pending));
        Some(id)
    }
    fn consume(&self, id: Uuid) -> Option<Pending> {
        self.0
            .lock()
            .expect("VV confirmations lock")
            .remove(&id)
            .and_then(|(expires, pending)| (expires > Instant::now()).then_some(pending))
    }
}

impl AppState {
    pub async fn review_vv_save(
        &self,
        project_id: &str,
        tag: &str,
        message: &str,
    ) -> ApiResult<SaveReview> {
        match self.review_vv(project_id, tag, message).await {
            Ok(reply) => success(reply),
            Err(err) => failure(err),
        }
    }

    async fn review_vv(
        &self,
        project_id: &str,
        tag: &str,
        message: &str,
    ) -> Result<SaveReview, ApiError> {
        if !cfg!(target_os = "linux") {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Reviewed VV saves in Hub require Linux.",
                false,
            ));
        }
        if !valid_text(tag, 200) || !valid_text(message, 4096) {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "Enter a tag and explicit local save message without control characters.",
                false,
            ));
        }
        let (root, binary) = self.vv_target(project_id)?;
        let tool_version = self.vv_save_capabilities(&binary).await?;
        let fingerprint = fingerprint(&binary).await?;
        let (reply, _) = self
            .run_vv_preview_cli(&binary, arguments("save-review", &root, tag, message))
            .await?;
        if reply.tool_version != tool_version {
            return Err(invalid_report());
        }
        if !reply.ok {
            return Err(vv_preview_error(&reply));
        }
        let reply: ReviewReply = serde_json::from_value(reply.data.ok_or_else(invalid_report)?)
            .map_err(|_| invalid_report())?;
        let preview = parse_preview(reply.preview, &root, tag)?;
        check_review(
            &reply.message,
            message,
            &reply.review_token,
            &reply.reviewed_files,
            &preview,
        )?;
        let confirmation_id = self
            .vv_save_confirmations
            .issue(Pending {
                project_id: project_id.into(),
                root,
                binary,
                fingerprint,
                tool_version,
                token: reply.review_token,
                tag: tag.into(),
                message: message.into(),
                directory: preview.archive_directory.clone(),
                files: preview.file_count,
                bytes: preview.total_uncompressed_bytes,
            })
            .ok_or_else(|| {
                api_error(
                    ErrorCode::Conflict,
                    "Too many open save reviews; wait for one to expire.",
                    false,
                )
            })?;
        Ok(SaveReview {
            preview,
            message: reply.message,
            reviewed_files: reply.reviewed_files,
            confirmation_id,
        })
    }

    pub fn discard_vv_save(&self, confirmation_id: Uuid) -> ApiResult<bool> {
        success(
            self.vv_save_confirmations
                .consume(confirmation_id)
                .is_some(),
        )
    }

    pub async fn apply_vv_save(&self, confirmation_id: Uuid) -> ApiResult<SaveOutcome> {
        let Some(pending) = self.vv_save_confirmations.consume(confirmation_id) else {
            return success(SaveOutcome::NotSaved { message: "This confirmation expired, was discarded, or was already used. No new save was attempted by this request." });
        };
        success(self.apply_reviewed_vv(pending).await)
    }

    async fn apply_reviewed_vv(&self, pending: Pending) -> SaveOutcome {
        let dependency_changed = SaveOutcome::NotSaved { message: "The approved VV program or project changed. Review the workspace or CLI installation before preparing a new save." };
        let Ok((root, binary)) = self.vv_target(&pending.project_id) else {
            return dependency_changed;
        };
        if root != pending.root
            || binary != pending.binary
            || !matches!(fingerprint(&binary).await, Ok(hash) if hash == pending.fingerprint)
            || !matches!(self.vv_save_capabilities(&binary).await, Ok(version) if version == pending.tool_version)
        {
            return dependency_changed;
        }
        let mut args = arguments("save-apply", &root, &pending.tag, &pending.message);
        args.extend([
            format!("--expected-review={}", pending.token).into(),
            "--yes".into(),
        ]);
        let Ok((reply, _)) = self.run_vv_preview_cli(&binary, args).await else {
            return uncertain(None);
        };
        if reply.tool_version != pending.tool_version {
            return uncertain(None);
        }
        if !reply.ok {
            return match reply.error {
                Some(err) => classify_error(&err.code, err.details, &pending.directory),
                None => uncertain(None),
            };
        }
        let Ok(applied) = serde_json::from_value::<ApplyReply>(reply.data.unwrap_or(Value::Null))
        else {
            return uncertain(None);
        };
        if !archive_in(&applied.archive_path, &pending.directory) {
            return uncertain(None);
        }
        let archive = applied.archive_path;
        if applied.tag != pending.tag
            || !applied.index_updated
            || !applied.version_updated
            || applied.hooks_run
            || applied.cloud_copied
        {
            return uncertain(Some(archive));
        }
        let copy = archive.clone();
        let verified = tauri::async_runtime::spawn_blocking(move || {
            verify_saved(
                &root,
                ExpectedSave {
                    archive: &copy,
                    tag: &pending.tag,
                    message: &pending.message,
                    files: pending.files,
                    bytes: pending.bytes,
                },
            )
        })
        .await
        .unwrap_or(false);
        if verified {
            SaveOutcome::Saved {
                archive_path: archive,
            }
        } else {
            uncertain(Some(archive))
        }
    }

    async fn vv_save_capabilities(&self, binary: &Path) -> Result<String, ApiError> {
        let (reply, bytes) = self
            .run_vv_preview_cli(binary, vec!["capabilities".into()])
            .await?;
        if !reply.ok {
            return Err(invalid_report());
        }
        let capabilities = parse_capabilities(&bytes)?;
        for (operation, read_only) in [("save-review", true), ("save-apply", false)] {
            let mut matches = capabilities
                .commands
                .iter()
                .filter(|cmd| cmd.name == operation);
            if !matches.next().is_some_and(|cmd| {
                cmd.read_only == read_only
                    && cmd.extensions.get("requiresNetwork") == Some(&Value::Bool(false))
            }) || matches.next().is_some()
            {
                return Err(api_error(
                    ErrorCode::ProtocolMismatch,
                    "Installed VV lacks the reviewed local save capability. No save was attempted.",
                    false,
                ));
            }
        }
        Ok(capabilities.tool_version)
    }
}

fn valid_text(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control)
}

fn arguments(verb: &str, root: &Path, tag: &str, message: &str) -> Vec<OsString> {
    vec![
        verb.into(),
        "--project".into(),
        root.as_os_str().into(),
        format!("--tag={tag}").into(),
        format!("--message={message}").into(),
    ]
}

fn check_review(
    actual_message: &str,
    expected_message: &str,
    token: &str,
    files: &[ReviewedFile],
    preview: &VvSavePreview,
) -> Result<(), ApiError> {
    if actual_message != expected_message
        || token.len() != 64
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
        || files.len() > 2048
        || files.len() as u64 != preview.file_count
        || preview.total_uncompressed_bytes > 512 * 1024 * 1024
    {
        return Err(invalid_report());
    }
    let mut seen = BTreeMap::new();
    let mut bytes = 0u64;
    let mut path_bytes = 0usize;
    for file in files {
        if !safe_relative(&file.path) || seen.insert(file.path.as_str(), file.bytes).is_some() {
            return Err(invalid_report());
        }
        bytes = bytes.checked_add(file.bytes).ok_or_else(invalid_report)?;
        path_bytes += file.path.len();
    }
    if path_bytes > 128 * 1024
        || bytes != preview.total_uncompressed_bytes
        || seen.contains_key("VERSION") != preview.version_update.included_in_zip
        || preview
            .files
            .iter()
            .any(|f| seen.get(f.path.as_str()) != Some(&f.bytes))
    {
        return Err(invalid_report());
    }
    Ok(())
}

fn classify_error(code: &str, details: BTreeMap<String, Value>, directory: &Path) -> SaveOutcome {
    match code {
        "REVIEW_STALE" => SaveOutcome::NotSaved { message: "The reviewed inputs changed. No new ZIP was published; review the scope again." },
        "STORE_LOCK_UNAVAILABLE" => SaveOutcome::NotSaved { message: "VV could not lock the archive store. No new ZIP was published." },
        "REVIEW_LIMIT" | "STORE_REVIEW_REQUIRED" | "INVALID_ARGUMENT" | "UNSUPPORTED_PLATFORM" => SaveOutcome::NotSaved { message: "VV refused the reviewed save before publication. Check the local archive store and prepare a new review." },
        "SAVE_PARTIAL" => {
            let Ok(partial) = serde_json::from_value::<PartialReply>(Value::Object(details.into_iter().collect())) else { return uncertain(None); };
            if !archive_in(&partial.archive_path, directory) || !partial.archive_published || partial.version_updated
                || partial.index_updated != (partial.stage == SaveStage::Version) {
                return uncertain(None);
            }
            SaveOutcome::Partial { archive_path: partial.archive_path, stage: partial.stage, index_updated: partial.index_updated }
        }
        _ => uncertain(None),
    }
}

fn archive_in(archive: &Path, directory: &Path) -> bool {
    archive.parent() == Some(directory)
        && archive
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| safe_relative(name) && name.ends_with(".zip"))
}

fn uncertain(archive_path: Option<PathBuf>) -> SaveOutcome {
    SaveOutcome::Uncertain { archive_path }
}

async fn fingerprint(binary: &Path) -> Result<blake3::Hash, ApiError> {
    let binary = binary.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        const LIMIT: u64 = 256 * 1024 * 1024;
        let unavailable = || {
            api_error(
                ErrorCode::DependencyMissing,
                "Cannot verify the approved VV executable.",
                false,
            )
        };
        if !std::fs::symlink_metadata(&binary)
            .is_ok_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
        {
            return Err(unavailable());
        }
        let file = std::fs::File::open(binary).map_err(|_| unavailable())?;
        let mut bounded = file.take(LIMIT + 1);
        let mut hash = blake3::Hasher::new();
        hash.update_reader(&mut bounded)
            .map_err(|_| unavailable())?;
        if bounded.limit() == 0 || bounded.limit() == LIMIT + 1 {
            return Err(unavailable());
        }
        Ok(hash.finalize())
    })
    .await
    .map_err(|_| {
        api_error(
            ErrorCode::InternalError,
            "VV executable verification worker failed.",
            false,
        )
    })?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn expired_confirmations_cannot_be_consumed() {
        let store = SaveConfirmations::default();
        let id = store
            .issue(Pending {
                project_id: "test".into(),
                root: "/project".into(),
                binary: "/bin/vv".into(),
                fingerprint: blake3::hash(b"fixture"),
                tool_version: "test".into(),
                token: "fixture".into(),
                tag: "tag".into(),
                message: "review".into(),
                directory: "/archive".into(),
                files: 1,
                bytes: 0,
            })
            .unwrap();
        store.0.lock().unwrap().get_mut(&id).unwrap().0 = Instant::now();
        assert!(store.consume(id).is_none());
        assert!(store.0.lock().unwrap().is_empty());
    }

    #[test]
    fn partials_require_a_reviewed_archive_path_and_consistent_stage_flags() {
        let directory = Path::new("/archive/store");
        for (stage, updated) in [("index", false), ("VERSION", true)] {
            let details = json!({"archivePath":"/archive/store/test.zip", "stage":stage, "archivePublished":true, "indexUpdated":updated, "versionUpdated":false});
            let parse = |data| {
                classify_error(
                    "SAVE_PARTIAL",
                    serde_json::from_value(data).unwrap(),
                    directory,
                )
            };
            let outcome = serde_json::to_value(parse(details.clone())).unwrap();
            assert_eq!(outcome["state"], "partial");
            assert_eq!(outcome["stage"], stage);
            let mut wrong_path = details.clone();
            wrong_path["archivePath"] = json!("/other/test.zip");
            assert!(matches!(
                parse(wrong_path),
                SaveOutcome::Uncertain { archive_path: None }
            ));
            let mut flags = details;
            flags["indexUpdated"] = json!(!updated);
            assert!(matches!(parse(flags), SaveOutcome::Uncertain { .. }));
        }
        assert!(matches!(
            classify_error("SAVE_REVIEW_FAILED", BTreeMap::new(), directory),
            SaveOutcome::Uncertain { .. }
        ));
        assert!(matches!(
            classify_error("REVIEW_STALE", BTreeMap::new(), directory),
            SaveOutcome::NotSaved { .. }
        ));
    }
}
