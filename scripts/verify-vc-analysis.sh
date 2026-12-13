#!/usr/bin/env bash
# Linux: test the real VC offline analysis contract through Hub.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
(cd "$repo/VibeCommand" && CARGO_TARGET_DIR="$repo/VibeCommand/target" cargo build --offline --locked --bin vc)
(
  cd "$repo/VibeHub"
  VC_E2E_BIN="$repo/VibeCommand/target/debug/vc" \
    cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --features test-fixtures \
    --test integration_smoke real_vc_offline_assessment_passes_literal_text_without_execution -- --ignored --exact
)
