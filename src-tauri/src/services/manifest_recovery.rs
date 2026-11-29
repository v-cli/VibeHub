//! Read-only Manifest evidence comparison, not permission to restore.
use crate::{repositories::StoredSyncManifest, security::workspace_path::is_link_like};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evidence {
    schema_version: u32,
    automatic_replay_allowed: bool,
    task_id: String,
    pair_id: String,
    target_root: PathBuf,
    before: Option<StoredSyncManifest>,
    after_candidate: Option<StoredSyncManifest>,
}
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestState {
    OriginalMatches,
    CandidateMatches,
    Diverged,
    Unavailable,
}

fn inspect(
    directory: &Path,
    target_root: &Path,
    pair_id: &str,
    current: Option<&StoredSyncManifest>,
) -> io::Result<ManifestState> {
    let status = super::sync_recovery::read_status(directory)?;
    if status.schema_version != 1
        || status.automatic_replay_allowed
        || status.target_root != target_root
        || status.pair_id != pair_id
    {
        return Err(io::Error::other(
            "Manifest evidence status binding mismatch",
        ));
    }
    let path = directory.join("manifest-recovery.json");
    let meta = fs::symlink_metadata(&path)?;
    if is_link_like(&meta) || !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(io::Error::other("Invalid Manifest evidence file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("Manifest evidence too large"));
    }
    // Missing `before` must not deserialize as absence of a database record.
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if value.get("before").is_none() || value.get("afterCandidate").is_none() {
        return Err(io::Error::other("Incomplete Manifest evidence"));
    }
    let evidence: Evidence = serde_json::from_value(value).map_err(io::Error::other)?;
    if evidence.schema_version != 1
        || evidence.automatic_replay_allowed
        || evidence.task_id.is_empty()
        || evidence.task_id != status.task_id
        || evidence.pair_id != pair_id
        || evidence.target_root != target_root
        || evidence
            .before
            .iter()
            .chain(evidence.after_candidate.iter())
            .any(|manifest| manifest.pair_id != pair_id || manifest.entries.len() > MAX_ENTRIES)
        || current.is_some_and(|manifest| manifest.pair_id != pair_id)
    {
        return Err(io::Error::other("Invalid Manifest evidence binding"));
    }
    if let Some(after) = &evidence.after_candidate {
        let next = evidence
            .before
            .as_ref()
            .map_or(0, |before| before.version)
            .checked_add(1);
        if next != Some(after.version) {
            return Err(io::Error::other("Invalid candidate version"));
        }
    }
    Ok(if current == evidence.before.as_ref() {
        ManifestState::OriginalMatches
    } else if evidence.after_candidate.is_some() && current == evidence.after_candidate.as_ref() {
        ManifestState::CandidateMatches
    } else {
        ManifestState::Diverged
    })
}
/// Call under the same participating resource lease as file review. Any missing,
/// legacy or malformed evidence remains unavailable, never implicitly clean.
pub fn classify(
    directory: &Path,
    target_root: &Path,
    pair_id: &str,
    current: Option<&StoredSyncManifest>,
) -> ManifestState {
    inspect(directory, target_root, pair_id, current).unwrap_or(ManifestState::Unavailable)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compares_complete_states_and_rejects_incomplete_or_misbound_evidence() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("target");
        let directory = temp.path().join(".vibegui-sync-test");
        fs::create_dir(&target).unwrap();
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("status.json"), serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"automaticReplayAllowed":false,"taskId":"task","pairId":"pair","targetRoot":target,"phase":"files_applied_manifest_pending","updatedAt":"now"})).unwrap()).unwrap();
        let candidate = StoredSyncManifest {
            pair_id: "pair".into(),
            version: 1,
            source_version_hash: "source".into(),
            target_version_hash: "target".into(),
            profile_version_hash: "profile".into(),
            identity_version_hash: "identity".into(),
            last_synced_at: "now".into(),
            created_at: "now".into(),
            entries: Default::default(),
        };
        let path = directory.join("manifest-recovery.json");
        assert_eq!(
            classify(&directory, &target, "pair", None),
            ManifestState::Unavailable
        );
        let mut evidence = serde_json::json!({"schemaVersion":1,"automaticReplayAllowed":false,"taskId":"task","pairId":"pair","targetRoot":target,"before":null,"afterCandidate":candidate});
        fs::write(&path, serde_json::to_vec(&evidence).unwrap()).unwrap();
        assert_eq!(
            classify(&directory, &target, "pair", None),
            ManifestState::OriginalMatches
        );
        assert_eq!(
            classify(&directory, &target, "pair", Some(&candidate)),
            ManifestState::CandidateMatches
        );
        let mut changed = candidate.clone();
        changed.source_version_hash = "external".into();
        assert_eq!(
            classify(&directory, &target, "pair", Some(&changed)),
            ManifestState::Diverged
        );
        assert_eq!(
            classify(&directory, &target, "other", None),
            ManifestState::Unavailable
        );
        evidence.as_object_mut().unwrap().remove("before");
        fs::write(&path, serde_json::to_vec(&evidence).unwrap()).unwrap();
        assert_eq!(
            classify(&directory, &target, "pair", None),
            ManifestState::Unavailable
        );
        // Candidate absence is unknown verification state, not DB deletion.
        evidence["before"] = serde_json::to_value(&candidate).unwrap();
        evidence["afterCandidate"] = serde_json::Value::Null;
        fs::write(&path, serde_json::to_vec(&evidence).unwrap()).unwrap();
        assert_eq!(
            classify(&directory, &target, "pair", Some(&candidate)),
            ManifestState::OriginalMatches
        );
        assert_eq!(
            classify(&directory, &target, "pair", None),
            ManifestState::Diverged
        );
        File::create(&path).unwrap().set_len(MAX_BYTES + 1).unwrap();
        assert_eq!(
            classify(&directory, &target, "pair", None),
            ManifestState::Unavailable
        );
        #[cfg(unix)]
        {
            fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(directory.join("status.json"), &path).unwrap();
            assert_eq!(
                classify(&directory, &target, "pair", None),
                ManifestState::Unavailable
            );
            fs::remove_file(&path).unwrap();
        }
        fs::write(&path, b"{").unwrap();
        assert_eq!(
            classify(&directory, &target, "pair", None),
            ManifestState::Unavailable
        );
    }
}
