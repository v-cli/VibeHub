#!/usr/bin/env bash
# Linux only: build ACF and run against a temporary mount and storage roots.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
(cd "$repo/acf" && CARGO_TARGET_DIR="$repo/acf/target" cargo build --offline --locked --bin acf)
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
(
  cd "$repo/VibeHub"
  ACF_E2E_BIN="$repo/acf/target/debug/acf" ACF_DATA_HOME="$scratch/data" ACF_CACHE_HOME="$scratch/cache" \
    cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --features test-fixtures \
    --test integration_smoke real_acf_status_and_explanation_share_cli_mount_without_mutation -- --ignored --exact
)
