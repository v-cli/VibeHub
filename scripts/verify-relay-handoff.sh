#!/usr/bin/env bash
# Real VR handoff in a disposable HOME, VR store and Git workspace; no remotes.
set -euo pipefail
hub="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if (( $# == 1 )); then
  vr="$(realpath -e -- "$1")"
  [[ -f "$vr" && -x "$vr" ]]
elif (( $# == 0 )); then
  vr="$hub/../VibeRemote/target/debug/vr"
  (cd "$hub/../VibeRemote" && cargo build --offline --locked --bin vr)
else
  printf 'Usage: %s [vr-binary]\n' "$0" >&2
  exit 2
fi
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
mkdir -p "$scratch/home" "$scratch/vr" "$scratch/config"
unset GH_TOKEN GITHUB_TOKEN SSH_AUTH_SOCK GH_CONFIG_DIR GIT_DIR GIT_WORK_TREE GIT_CONFIG GIT_CONFIG_COUNT
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
cd "$hub"
# Resolve the exact executable via Cargo rather than assuming the build hash.
runner="$(cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --no-default-features --test relay_desktop --no-run --message-format=json | node -e 'let s=""; process.stdin.on("data",c=>s+=c); process.stdin.on("end",()=>{const rows=s.trim().split("\n").map(JSON.parse);const exe=rows.find(row=>row.target?.name==="relay_desktop"&&row.executable)?.executable;if(!exe)process.exit(1);console.log(exe);})')"
HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" VIBEREMOTE_HOME="$scratch/vr" VR_E2E_BIN="$vr" "$runner" --ignored --exact real_relay_handoff_copies_then_separately_reviews_and_blocks_conflicts
