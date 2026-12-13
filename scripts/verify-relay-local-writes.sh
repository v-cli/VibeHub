#!/usr/bin/env bash
# Exercise Relay's one-Pair reviewed write against real VR in disposable state.
set -euo pipefail
hub="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if (( $# == 1 )); then
  vr="$(realpath -e -- "$1")"
  [[ -f "$vr" && -x "$vr" ]]
elif (( $# == 0 )); then
  vr="$hub/../VibeRemote/target/debug/vr"
  (cd "$hub/../VibeRemote" && CARGO_TARGET_DIR="$hub/../VibeRemote/target" cargo build --offline --locked --bin vr)
else
  printf 'Usage: %s [vr-binary]\n' "$0" >&2
  exit 2
fi
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
mkdir -p "$scratch/vr" "$scratch/gh" "$scratch/config"
unset GH_TOKEN GITHUB_TOKEN SSH_AUTH_SOCK GIT_DIR GIT_WORK_TREE GIT_CONFIG GIT_CONFIG_COUNT
export VIBEREMOTE_HOME="$scratch/vr" GH_CONFIG_DIR="$scratch/gh" XDG_CONFIG_HOME="$scratch/config" VR_E2E_BIN="$vr"
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
cd "$hub"
cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --no-default-features --test relay_desktop -- --ignored --exact real_relay_exclude_is_project_bound_and_single_use
