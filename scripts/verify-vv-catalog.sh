#!/usr/bin/env bash
# Linux: create a real VV archive in disposable state and inspect it through Hub.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
(cd "$repo/VibeVersion" && CARGO_TARGET_DIR="$repo/VibeVersion/target" cargo build --offline --locked --bin vv)
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
(
  cd "$repo/VibeHub"
  VV_E2E_BIN="$repo/VibeVersion/target/debug/vv" VV_ARCHIVE_ROOT="$scratch/archives" XDG_CONFIG_HOME="$scratch/config" \
    cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --features test-fixtures \
    --test integration_smoke real_vv_archive_catalog_distinguishes_missing_index_from_missing_zip -- --ignored --exact
)
