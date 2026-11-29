#!/usr/bin/env bash
# Run on a Linux release checkout after pnpm install --frozen-lockfile.
# This gate never uploads. Cargo treats the freshly built, git-ignored UI as dirty.
set -euo pipefail
cd "$(dirname "$0")/../.."
# Run the build script with the already-installed binaries; do not resolve packages here.
npm run build
cd src-tauri
if [[ -n $(git status --porcelain --untracked-files=all -- .) ]]; then
  echo 'Commit or remove changes in src-tauri before verifying a release.' >&2
  exit 1
fi
list=$(mktemp)
trap 'rm -f "$list"' EXIT
cargo package --locked --list --allow-dirty > "$list"
grep -Fxq dist/index.html "$list"
grep -Eq '^dist/assets/[^/]+\.js$' "$list"
while IFS= read -r path; do
  case "$path" in
    dist/*|Cargo.toml.orig|.cargo_vcs_info.json) continue ;;
  esac
  # Only generated frontend and Cargo metadata may come from outside Git.
  git ls-files --error-unmatch -- "$path" >/dev/null
done < "$list"
cargo package --locked --allow-dirty
