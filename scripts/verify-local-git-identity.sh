#!/usr/bin/env bash
# Linux: inspect synthetic local VR and gh state; no credentials or network.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
gh_bin="$(type -P gh)"
(cd "$repo/VibeRemote" && CARGO_TARGET_DIR="$repo/VibeRemote/target" cargo build --offline --locked --bin vr)
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
(
  cd "$repo/VibeHub"
  VR_E2E_BIN="$repo/VibeRemote/target/debug/vr" GH_E2E_BIN="$gh_bin" \
    VIBEREMOTE_HOME="$scratch/vr" GH_CONFIG_DIR="$scratch/gh" \
    cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --features test-fixtures \
    --test integration_smoke real_local_identity_keeps_git_author_gh_account_and_vr_routes_separate -- --ignored --exact
)
