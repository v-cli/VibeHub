use super::*;
use serde_json::json;
use tempfile::tempdir;

fn pair(private_root: &Path, name: &str) -> VrPair {
    VrPair {
        id: Uuid::new_v4().to_string(),
        name: name.into(),
        private_root: private_root.to_string_lossy().into_owned(),
        git_root: "/fixture/git".into(),
        profile_id: "profile".into(),
    }
}

#[test]
fn matches_only_complete_canonical_roots_and_preserves_multiple_candidates() {
    let temp = tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let nested = root.join("child");
    fs::create_dir(&nested).unwrap();
    let first = pair(&root, "unrelated-name");
    let second = pair(&root.join("."), "second");
    let id = second.id.clone();
    let result = match_pairs(
        &root,
        vec![
            first,
            second,
            pair(&nested, "nested"),
            pair(&root.join("not-mounted"), "missing"),
        ],
    )
    .unwrap();
    assert_eq!(result.pairs.len(), 2);
    assert_eq!(result.unavailable_roots, 1);
    assert_eq!(take_pair(result, &id).unwrap().name, "second");
    assert_eq!(
        take_pair(
            match_pairs(&root, vec![pair(&nested, "nested")]).unwrap(),
            &id
        )
        .unwrap_err()
        .code,
        ErrorCode::NotFound
    );
}

#[test]
fn request_and_capability_fail_closed() {
    for request in [
        json!({"kind":"pair", "projectId":"a", "pairId":"b", "online":true}),
        json!({"kind":"account", "alias":"a", "argv":["--online"]}),
        json!({"kind":"git.identity-bind"}),
        json!({"kind":"tools", "refresh":true}),
    ] {
        assert!(serde_json::from_value::<RelayRead>(request).is_err());
    }
    assert!(serde_json::from_value::<RelayRead>(
        json!({"kind":"pair","projectId":"a","pairId":"b"})
    )
    .is_ok());
    assert!(!valid_selector("--online"));
    let offline = json!({"name":"git.identity-list","readOnly":true,"requiresNetwork":false,"mayRequireNetwork":true});
    assert!(require_offline(&json!({"commands":[offline]}), "git.identity-list").is_ok());
    for capabilities in [
        json!({"commands":[{"name":"git.identity-list","readOnly":true}]}),
        json!({"commands":[{"name":"git.identity-list","readOnly":true,"requiresNetwork":true}]}),
        json!({"commands":[offline,offline]}),
        json!({"commands":[]}),
    ] {
        assert_eq!(
            require_offline(&capabilities, "git.identity-list")
                .unwrap_err()
                .code,
            ErrorCode::ProtocolMismatch
        );
    }
}

#[test]
fn account_output_omits_paths_and_distinguishes_directions() {
    let id = Uuid::new_v4().to_string();
    let fixture = json!({"provider":"github","host":"github.com","alias":"team","login":"team-example","githubId":9007199254740993_u64,"ghPath":"/fixture/private/bin/gh"});
    let binding = |direction| json!({"pair":{"id":id,"name":"my-pair","privateRoot":"/fixture/private"},"remote":"origin","direction":direction,"approvedEndpoint":{"hash":"not-for-the-ui"}});
    let detail = parse_account_detail("team", json!({"account":fixture,"onlineChecked":false,"bindings":[binding("fetch"),binding("push")]})).unwrap();
    let response = serde_json::to_value(detail).unwrap();
    assert_eq!(response["account"]["subject"], "9007199254740993");
    assert_eq!(response["bindings"][0]["direction"], "fetch");
    assert_eq!(response["bindings"][1]["direction"], "push");
    let text = response.to_string();
    for field in [
        "privateRoot",
        "ghPath",
        "approvedEndpoint",
        "/fixture/private",
    ] {
        assert!(!text.contains(field));
    }
    assert!(parse_account_detail(
        "other",
        json!({"account":fixture,"onlineChecked":false,"bindings":[]})
    )
    .is_err());
    assert!(parse_account_detail(
        "team",
        json!({"account":fixture,"onlineChecked":true,"bindings":[]})
    )
    .is_err());
}

#[test]
fn partial_identity_coverage_is_not_implicitly_complete() {
    let id = Uuid::new_v4().to_string();
    let row = json!({"pair":{"id":id,"name":"unavailable-pair"},"error":{"message":"do not serialize CLI errors"}});
    let value = parse_identity_coverage(
        json!({"identities":[row],"unavailableCount":1,"onlineRequested":false}),
    )
    .unwrap();
    assert_eq!(value.inspected_pairs, 0);
    assert_eq!(value.unavailable_pairs, ["unavailable-pair"]);
    assert!(parse_identity_coverage(
        json!({"identities":[row],"unavailableCount":0,"onlineRequested":false})
    )
    .is_err());
}
