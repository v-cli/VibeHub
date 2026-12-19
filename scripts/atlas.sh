#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
ui="$root/crates/vibehub-ui"
host="$root/src-tauri"

native() (
  cd "$host"
  # Use a different Cargo output directory, including for the executable.
  export CARGO_TARGET_DIR="$host/target/atlas-candidate"
  export TAURI_CONFIG
  TAURI_CONFIG=$(<tauri.atlas.conf.json)
  cargo "$@" --locked --features atlas-candidate --bin VibeHub
)

case ${1:-} in
  serve) cd "$ui"; exec trunk serve --dist target/trunk-dev ;;
  build) cd "$ui"; exec trunk build --release ;;
  # Run the dev host in a second terminal after `serve` is ready.
  desktop-dev) native run --no-default-features ;;
  desktop-build)
    "$root/scripts/atlas.sh" build
    native build --release
    ;;
  *) printf '%s\n' 'Usage: bash scripts/atlas.sh {serve|build|desktop-dev|desktop-build}' >&2; exit 2 ;;
esac
