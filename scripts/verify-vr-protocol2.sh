#!/usr/bin/env bash
# Isolated, opt-in integration check against a real VR Protocol 2 binary.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
(cd "$repo/VibeRemote" && cargo build --locked --bin vr)
root="$(mktemp -d)"
trap 'rm -rf -- "$root"' EXIT
mkdir "$root/vr"
(
  cd "$repo/VibeHub"
  VIBEREMOTE_HOME="$root/vr" VR_E2E_BIN="$repo/VibeRemote/target/debug/vr" \
    cargo test --locked --manifest-path src-tauri/Cargo.toml --features test-fixtures \
    --test integration_smoke real_vr_protocol_2_pair_sync_git_contract -- --ignored --exact
)
