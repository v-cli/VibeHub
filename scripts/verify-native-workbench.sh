#!/usr/bin/env bash
# Native Linux smoke in a disposable Wayland compositor and D-Bus session.
set -euo pipefail
hub="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
binary="$hub/src-tauri/target/debug/VibeHub"
historical=""
if [[ "${1:-}" == --binary && ( $# == 2 || ( $# == 4 && "$3" == --historical ) ) ]]; then
  binary="$(realpath -e -- "$2")"
  [[ -x "$binary" && -f "$binary" ]]
  if (( $# == 4 )); then
    historical="$(realpath -e -- "$4")"
    [[ -x "$historical" && -f "$historical" ]]
    if cmp -s -- "$binary" "$historical"; then
      printf '%s\n' 'The candidate and historical executable must be different builds.' >&2
      exit 1
    fi
  fi
elif (( $# != 0 )); then
  printf 'Usage: %s [--binary PATH [--historical PATH]]\n' "$0" >&2
  exit 2
else
  if [[ ! -d "$hub/src-tauri/dist/assets" ]]; then
    printf '%s\n' 'Build the frontend with pnpm build before running this smoke.' >&2
    exit 1
  fi
  (cd "$hub" && cargo build --offline --locked --manifest-path src-tauri/Cargo.toml --bin VibeHub)
fi
for tool in dbus-run-session dbus-update-activation-environment sway Xwayland WebKitWebDriver swaymsg xdotool python3 node; do
  command -v "$tool" >/dev/null || { printf 'Required for native smoke: %s\n' "$tool" >&2; exit 1; }
done
(cd "$hub/../VibeVersion" && CARGO_TARGET_DIR="$hub/../VibeVersion/target" cargo build --offline --locked --bin vv)
# Use VR's debug-only GitHub test hook; never use the real identity API in this smoke.
(cd "$hub/../VibeRemote" && CARGO_TARGET_DIR="$hub/../VibeRemote/target" cargo build --offline --locked --features test-hooks --bin vr)
scratch="$(mktemp -d)"
cleanup() {
  if mountpoint -q "$scratch/runtime/doc" && command -v fusermount3 >/dev/null; then
    fusermount3 -u "$scratch/runtime/doc" || true
  fi
  # Portal helpers may still be exiting as dbus-run-session returns.
  for _ in {1..10}; do
    if rm -rf -- "$scratch" 2>/dev/null; then return; fi
    sleep .2
  done
  rm -rf -- "$scratch"
}
trap cleanup EXIT
mkdir -m 700 "$scratch/runtime" "$scratch/home"
mkdir -p "$scratch/vibe/gui/local-tools" "$scratch/vibe/bin"
cp "$hub/../VibeVersion/target/debug/vv" "$scratch/vibe/bin/vv"
cp "$hub/../VibeRemote/target/debug/vr" "$scratch/vr-fixture"
printf '%s\n' '#!/usr/bin/bash' "export VR_TEST_GITHUB_CURL='$scratch/github-user-fixture'" "exec '$scratch/vr-fixture' \"\$@\"" > "$scratch/vibe/bin/vr"
chmod 700 "$scratch/vibe/bin/vr"
# In this isolated session the only tool is Python's standard JSON CLI.
# Neither its name nor its argv is registered in the product code.
export HOME="$scratch/home" USERPROFILE="$scratch/home"
export XDG_RUNTIME_DIR="$scratch/runtime" XDG_CONFIG_HOME="$scratch/config"
export XDG_DATA_HOME="$scratch/data" XDG_CACHE_HOME="$scratch/cache"
export VIBE_HOME="$scratch/vibe" VIBE_NATIVE_ROOT="$scratch" VIBE_NATIVE_BINARY="$binary"
export VIBE_NATIVE_HISTORICAL="$historical"
export VIBE_NATIVE_PYTHON="$(realpath "$(type -P python3)")"
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
export GDK_BACKEND=x11 GTK_USE_PORTAL=0 TAURI_WEBVIEW_AUTOMATION=true NO_AT_BRIDGE=1
export LANG=C.UTF-8 LC_ALL=C.UTF-8 XDG_CURRENT_DESKTOP=sway
export VIBE_NATIVE_PARENT_DISPLAY="${DISPLAY:-}"
unset DISPLAY WAYLAND_DISPLAY SWAYSOCK DBUS_SESSION_BUS_ADDRESS
# Do not inherit tool homes or auth variables from a real session.
unset GH_CONFIG_DIR GH_TOKEN GITHUB_TOKEN SSH_AUTH_SOCK GIT_DIR GIT_WORK_TREE ACF_DATA_HOME ACF_CACHE_HOME VIBEREMOTE_HOME
export VV_ARCHIVE_ROOT="$scratch/archives"
printf 'xwayland force\noutput * mode 1280x900\n' > "$scratch/sway.conf"
if ! dbus-run-session -- bash -c '
  set -euo pipefail
  trap '\''kill ${driver:-} ${compositor:-} 2>/dev/null || true; wait 2>/dev/null || true'\'' EXIT
  sway -c "$VIBE_NATIVE_ROOT/sway.conf" > "$VIBE_NATIVE_ROOT/sway.log" 2>&1 & compositor=$!
  for _ in {1..100}; do
    [[ -S "$XDG_RUNTIME_DIR/wayland-1" ]] && break
    kill -0 "$compositor"
    sleep .05
  done
  [[ -S "$XDG_RUNTIME_DIR/wayland-1" ]]
  export WAYLAND_DISPLAY=wayland-1
  export SWAYSOCK="$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name "sway-ipc.*.sock" -print -quit)"
  swaymsg exec "printenv DISPLAY > $VIBE_NATIVE_ROOT/test-display" > /dev/null
  for _ in {1..100}; do [[ -s "$VIBE_NATIVE_ROOT/test-display" ]] && break; sleep .05; done
  export DISPLAY="$(<"$VIBE_NATIVE_ROOT/test-display")"
  [[ "$DISPLAY" =~ ^:[0-9]+$ && "$DISPLAY" != "$VIBE_NATIVE_PARENT_DISPLAY" ]]
  dbus-update-activation-environment DISPLAY WAYLAND_DISPLAY GDK_BACKEND GTK_USE_PORTAL XDG_RUNTIME_DIR
  VIBE_NATIVE_PORT="$(node -e '\''require("node:net").createServer().listen(0,"127.0.0.1",function(){console.log(this.address().port);this.close()})'\'')"
  export VIBE_NATIVE_PORT
  WebKitWebDriver --host=local --port="$VIBE_NATIVE_PORT" > "$VIBE_NATIVE_ROOT/driver.log" 2>&1 & driver=$!
  node "$1"
' bash "$hub/tests/scripts/native-workbench.mjs" > "$scratch/test.log" 2>&1; then
  tail -35 "$scratch/test.log" >&2
  tail -15 "$scratch/driver.log" >&2
  exit 1
fi
grep '^PASS ' "$scratch/test.log"
