#!/usr/bin/env bash
# Exercise a locally built, trusted Debian bundle without installing on the host.
set -euo pipefail
hub="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if (( $# < 1 || $# > 2 )); then
  printf 'Usage: %s CANDIDATE.deb [HISTORICAL_ELF]\n' "$0" >&2
  exit 2
fi
candidate="$(realpath -e -- "$1")"
[[ -f "$candidate" ]]
for tool in ar bsdtar sha256sum; do
  command -v "$tool" >/dev/null || { printf 'Required for pilot bundle: %s\n' "$tool" >&2; exit 1; }
done
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
mkdir "$scratch/control" "$scratch/install"
[[ "$(ar p "$candidate" debian-binary)" == 2.0 ]]
members="$(ar t "$candidate")"
for kind in control data; do
  mapfile -t matches < <(grep -E "^${kind}\.tar(\.(gz|xz|zst|bz2))?$" <<< "$members")
  if (( ${#matches[@]} != 1 )); then
    printf 'Expected one %s archive in the Debian bundle.\n' "$kind" >&2
    exit 1
  fi
  destination="$scratch/control"
  [[ "$kind" == control ]] || destination="$scratch/install"
  ar p "$candidate" "${matches[0]}" | bsdtar -xf - -C "$destination"
done
metadata="$scratch/control/control"
grep -E '^Package: [[:alnum:]+.-]+$' "$metadata"
grep -E '^Version: [^[:space:]]+$' "$metadata"
grep -E '^Architecture: [^[:space:]]+$' "$metadata"
grep -E '^Depends: .+$' "$metadata"
payload="$scratch/install/usr/bin/VibeHub"
[[ -f "$payload" && -x "$payload" && ! -L "$payload" ]]
shopt -s nullglob
desktop_files=("$scratch"/install/usr/share/applications/*.desktop)
(( ${#desktop_files[@]} == 1 ))
grep -E '^Exec=VibeHub([[:space:]]|$)' "${desktop_files[0]}"
sha256sum -- "$candidate"
printf '%s\n' 'PASS Debian payload, metadata and launcher entry in temporary install tree (no dpkg transaction)'
args=(--binary "$payload")
if (( $# == 2 )); then
  sha256sum -- "$2"
  args+=(--historical "$2")
else
  printf '%s\n' 'SKIP historical binary and packaged v8 migration rehearsal (no historical ELF supplied)'
fi
bash "$hub/scripts/verify-native-workbench.sh" "${args[@]}"
