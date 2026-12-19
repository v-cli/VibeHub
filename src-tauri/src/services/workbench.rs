//! Host-owned allowlist for the workbench's initial read-only operations.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// No arbitrary command names, paths or arguments cross this boundary.
#[derive(Debug, Deserialize)]
#[serde(tag = "operationId", deny_unknown_fields)]
pub enum ReadOperation {
    #[serde(rename = "vr.pair.list")]
    VrPairList {},
    #[serde(rename = "vr.profile.list")]
    VrProfileList {},
    #[serde(rename = "vr.profile.preview-exclude", rename_all = "camelCase")]
    VrProfilePreviewExclude { pair_id: String, exclude: String },
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum ReadResponse {
    Pairs(VrPairList),
    Profiles(VrProfileList),
    ExcludePreview(Box<VrExcludePreview>),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VrPairList {
    pub pairs: Vec<VrPair>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VrPair {
    pub id: String,
    pub name: String,
    pub private_root: String,
    pub git_root: String,
    pub profile_id: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct VrProfileList {
    pub profiles: Vec<VrProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct VrProfile {
    pub id: String,
    pub name: String,
    pub version: u64,
    pub rules: VrRules,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct VrRules {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub preserve: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct VrPairReference {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VrExcludePreview {
    pub pair_id: String,
    pub profile: VrProfile,
    pub proposed_rules: VrRules,
    pub referenced_by: Vec<VrPairReference>,
    pub changed: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrepareExclude {
    pub pair_id: String,
    pub exclude: String,
    pub scope: ExcludeScope,
    pub profile_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExcludeScope {
    CurrentPair,
    SharedProfile,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedExclude {
    pub preview: VrExcludePreview,
    pub confirmation_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedExcludeReview {
    #[serde(flatten)]
    pub preview: VrExcludePreview,
    pub target: serde_json::Value,
    pub review_token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcludeApplied {
    pub pair_id: String,
    pub profile: VrProfile,
    pub affected_pair_ids: Vec<String>,
    pub project_files_changed: bool,
}

/// Relay only exposes a one-Pair review, with the indexed project checked again at apply.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrepareRelayExclude {
    pub project_id: String,
    pub pair_id: String,
    pub exclude: String,
    pub profile_name: String,
}

pub(crate) struct RelayExcludeTarget {
    pub(crate) project_id: String,
    pub(crate) root: PathBuf,
    pub(crate) pair: VrPair,
}

pub(crate) struct PendingExclude {
    pub relay_target: Option<RelayExcludeTarget>,
    pub request: PrepareExclude,
    pub executable: PathBuf,
    pub fingerprint: blake3::Hash,
    pub tool_version: String,
    pub review_token: String,
    pub preview: VrExcludePreview,
}

#[derive(Default)]
pub(crate) struct ExcludeConfirmations(Mutex<HashMap<Uuid, (Instant, PendingExclude)>>);

impl ExcludeConfirmations {
    pub fn issue(&self, pending: PendingExclude) -> Option<Uuid> {
        let mut entries = self.0.lock().expect("exclude confirmation lock");
        let now = Instant::now();
        // A fresh review for the same Pair supersedes any earlier review.
        entries.retain(|_, (expires, previous)| {
            *expires > now && previous.request.pair_id != pending.request.pair_id
        });
        if entries.len() >= 16 {
            return None;
        }
        let id = Uuid::new_v4();
        entries.insert(id, (now + Duration::from_secs(300), pending));
        Some(id)
    }

    pub fn consume(&self, id: Uuid) -> Option<PendingExclude> {
        self.consume_if(id, |_| true)
    }

    pub(crate) fn revoke_project_reviews(&self, project_id: &str) {
        self.0
            .lock()
            .expect("exclude confirmation lock")
            .retain(|_, (_, pending)| {
                pending
                    .relay_target
                    .as_ref()
                    .is_none_or(|target| target.project_id != project_id)
            });
    }

    pub fn consume_if(
        &self,
        id: Uuid,
        matches: impl FnOnce(&PendingExclude) -> bool,
    ) -> Option<PendingExclude> {
        let mut entries = self.0.lock().expect("exclude confirmation lock");
        if !matches(&entries.get(&id)?.1) {
            return None;
        }
        entries
            .remove(&id)
            .and_then(|(expires, pending)| (expires > Instant::now()).then_some(pending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_registered_read_operations_without_extra_fields_are_decoded() {
        assert!(
            serde_json::from_value::<ReadOperation>(json!({"operationId":"vr.pair.list"})).is_ok()
        );
        for bad in [
            json!({"operationId":"vr.sync.apply"}),
            json!({"operationId":"vr.pair.list", "options":{"confirm":true}}),
            json!({"operationId":"vr.pair.list", "argv":["--state-dir", "/elsewhere"]}),
        ] {
            assert!(serde_json::from_value::<ReadOperation>(bad).is_err());
        }
    }

    #[test]
    fn relay_cannot_request_shared_scope_and_expired_approval_is_removed() {
        let input = json!({"projectId":"hub-id","pairId":"vr-id","exclude":"scratch/","profileName":"local-rules"});
        assert!(serde_json::from_value::<PrepareRelayExclude>(input.clone()).is_ok());
        let mut bad = input;
        bad["scope"] = json!("shared-profile");
        assert!(serde_json::from_value::<PrepareRelayExclude>(bad).is_err());
        let store = ExcludeConfirmations::default();
        let pending = PendingExclude {
            relay_target: None,
            request: PrepareExclude { pair_id:"pair".into(), exclude:"scratch/".into(), scope:ExcludeScope::CurrentPair, profile_name:Some("local-rules".into()) },
            executable:"/fixture/vr".into(),
            fingerprint:blake3::hash(b"fixture"),
            tool_version:"fixture".into(), review_token:"fixture".into(),
            preview: serde_json::from_value(json!({"pairId":"pair","profile":{"id":"default","name":"Default","version":1,"rules":{"include":[],"exclude":[],"preserve":[]}},"proposedRules":{"include":[],"exclude":["scratch/"],"preserve":[]},"referencedBy":[],"changed":true})).unwrap(),
        };
        let id = store.issue(pending).unwrap();
        store.0.lock().unwrap().get_mut(&id).unwrap().0 = Instant::now() - Duration::from_secs(1);
        assert!(store.consume(id).is_none());
        assert!(store.0.lock().unwrap().is_empty());
    }

    #[test]
    fn pair_response_requires_the_fields_consumed_by_the_ui() {
        let row = json!({"id":"p", "name":"demo", "privateRoot":"/private", "gitRoot":"/git", "profileId":"default", "version":1});
        let result: VrPairList = serde_json::from_value(json!({"pairs":[row]})).unwrap();
        assert_eq!(result.pairs[0].profile_id, "default");
        assert!(serde_json::from_value::<VrPairList>(json!({"pairs":[{"id":"p"}]})).is_err());
    }
}
