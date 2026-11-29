#!/usr/bin/env bash
# Isolated, opt-in integration check against a real VR Protocol 2 binary.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cargo build --manifest-path "$repo/VibeRemote/Cargo.toml" --locked --bin vr
root="$(mktemp -d)"
trap 'rm -rf -- "$root"' EXIT
mkdir "$root/vr"
VIBEREMOTE_HOME="$root/vr" VR_E2E_BIN="$repo/VibeRemote/target/debug/vr" \
  cargo test --manifest-path "$repo/VibeHub/src-tauri/Cargo.toml" \
  --test integration_smoke real_vr_protocol_2_pair_sync_git_contract -- --ignored --exact
