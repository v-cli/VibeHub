#!/usr/bin/env bash
# Run from a local Linux graphical session with tauri-driver and WebKitWebDriver.
# Only the disposable XDG paths below are used to seed and open the candidate.
set -euo pipefail
root=$(cd -- "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
if (( $# < 2 || $# > 3 )) || [[ -n ${3:-} && ${3:-} != --handoff && ${3:-} != --measure && ${3:-} != --exclude && ${3:-} != --catalog && ${3:-} != --register && ${3:-} != --metadata && ${3:-} != --visibility && ${3:-} != --relocate && ${3:-} != --pair-directory && ${3:-} != --hub-unlink && ${3:-} != --hub-create && ${3:-} != --hub-edit && ${3:-} != --hub-profiles && ${3:-} != --profile-create ]]; then
  printf 'Usage: %s <candidate-binary> <local-vr-binary> [--handoff|--measure|--exclude|--catalog|--register|--metadata|--visibility|--relocate|--pair-directory|--hub-unlink|--hub-create|--hub-edit|--hub-profiles|--profile-create]\n' "$0" >&2
  exit 2
fi
app=$(realpath -e -- "$1")
vr=$(realpath -e -- "$2")
[[ -f "$app" && -x "$app" && -f "$vr" && -x "$vr" ]]
port=${ATLAS_DRIVER_PORT:-4444}
if [[ ! "$port" =~ ^[0-9]{4,5}$ ]] || (( 10#$port >= 65535 )); then
  printf 'ATLAS_DRIVER_PORT must be between 1000 and 65534.\n' >&2
  exit 2
fi
scratch=$(mktemp -d)
driver_pid=''
cleanup() {
  if [[ -n "$driver_pid" ]]; then kill "$driver_pid" 2>/dev/null || true; wait "$driver_pid" 2>/dev/null || true; fi
  rm -rf -- "$scratch"
}
trap cleanup EXIT
export ATLAS_TEST_ROOT="$scratch" VR_E2E_BIN="$vr"
mode=${3:-}
catalog_write=false
if [[ $mode == --register || $mode == --metadata || $mode == --visibility || $mode == --relocate ]]; then catalog_write=true; fi
export ATLAS_TEST_MODE="${mode#--}"
# Cargo uses its existing toolchain and cache even under the disposable HOME.
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" XDG_CACHE_HOME="$scratch/cache"
export XDG_DATA_HOME="$scratch/candidate/data" VIBE_HOME="$scratch/stable" VIBEREMOTE_HOME="$scratch/unused-vr"
unset GH_TOKEN GITHUB_TOKEN SSH_AUTH_SOCK GH_CONFIG_DIR GIT_DIR GIT_WORK_TREE GIT_CONFIG GIT_CONFIG_COUNT GIT_CONFIG_PARAMETERS
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$VIBE_HOME" "$VIBEREMOTE_HOME"
cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --no-default-features \
  --test relay_desktop -- --ignored --exact seed_atlas_desktop_fixture
fixture="$scratch/candidate"
registry="$XDG_DATA_HOME/com.v-cli.vibehub.atlas/vr"
cp -- "$registry/state.json" "$scratch/state-before.json"
cp -a -- "$registry/plans" "$scratch/plans-before"
cp -- "$fixture/worktree/.git/index" "$scratch/index-before"
head=$(git -C "$fixture/worktree" rev-parse HEAD)
if [[ $mode == --handoff || $mode == --exclude || $mode == --pair-directory ]]; then
  cp -- "$fixture/orbit-tree/.git/index" "$scratch/orbit-index-before"
  orbit_head=$(git -C "$fixture/orbit-tree" rev-parse HEAD)
fi
if [[ $mode == --handoff ]]; then
  cp -- "$registry/git-accounts.json" "$scratch/atlas-accounts-before.json"
fi
if [[ $mode == --exclude || $mode == --pair-directory ]]; then
  cp -a -- "$fixture/workspace" "$scratch/workspace-before"
  cp -a -- "$fixture/worktree" "$scratch/worktree-before"
  cp -a -- "$fixture/orbit-tree" "$scratch/orbit-tree-before"
  cp -a -- "${registry%/vr}/safety-snapshots" "$scratch/snapshots-before"
  cp -a -- "$registry/baselines" "$scratch/baselines-before"
fi
if [[ $mode == --catalog || $mode == --hub-unlink || $mode == --hub-create || $mode == --hub-edit || $mode == --hub-profiles || $mode == --profile-create ]] || $catalog_write; then
  cp -a -- "$fixture/workspace" "$scratch/catalog-workspace-before"
  cp -a -- "$fixture/worktree" "$scratch/catalog-worktree-before"
  cp -a -- "$registry/baselines" "$scratch/catalog-baselines-before"
fi
if [[ $mode == --catalog || $mode == --hub-unlink || $mode == --hub-create || $mode == --hub-edit || $mode == --hub-profiles || $mode == --profile-create ]]; then
  cp -a -- "$fixture/alt-tree" "$scratch/catalog-alt-before"
  cp -a -- "${registry%/vr}/safety-snapshots" "$scratch/catalog-snapshots-before"
fi
if [[ $mode == --hub-create || $mode == --hub-edit ]]; then cp -a -- "$fixture/hub-new-target" "$scratch/hub-new-target-before"; fi
if [[ $mode == --hub-edit ]]; then cp -a -- "$fixture/hub-edit-target" "$scratch/hub-edit-target-before"; fi
if [[ $mode == --relocate ]]; then
  for name in moved duplicate escape; do cp -a -- "$fixture/$name" "$scratch/$name-before"; done
fi
if $catalog_write; then
  cp -a -- "${registry%/vr}/safety-snapshots" "$scratch/registration-snapshots-before"
fi
dump_catalog() {
  python3 - "${registry%/vr}/vibegui.sqlite3" <<'PY'
import sqlite3
import sys
from pathlib import Path

with sqlite3.connect(Path(sys.argv[1]).as_uri() + '?mode=ro', uri=True) as db:
    print('\n'.join(db.iterdump()))
PY
}
if [[ $mode == --catalog || $mode == --exclude || $mode == --pair-directory || $mode == --hub-unlink || $mode == --hub-create || $mode == --hub-edit || $mode == --hub-profiles || $mode == --profile-create ]] || $catalog_write; then dump_catalog >"$scratch/catalog-before.sql"; fi
base="http://127.0.0.1:$port"
# Do not accidentally attach to a driver that is already in use.
python3 - "$port" <<'PY'
import socket
import sys
for port in [int(sys.argv[1]), int(sys.argv[1]) + 1]:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", port))
PY
tauri-driver --port "$port" --native-port "$((10#$port + 1))" >"$scratch/driver.log" 2>&1 &
driver_pid=$!
if ! python3 - "$base" <<'PY'
import sys
import time
import urllib.request
for _ in range(100):
    try:
        with urllib.request.urlopen(sys.argv[1] + "/status", timeout=0.5):
            break
    except OSError:
        time.sleep(0.1)
else:
    sys.exit("Atlas WebDriver did not respond")
PY
then
  tail -30 "$scratch/driver.log" >&2
  exit 1
fi
kill -0 "$driver_pid"
if [[ ${3:-} == --measure ]]; then
  args=(--driver "$base" --desktop "$app" --samples "${ATLAS_MEASURE_SAMPLES:-5}")
  if [[ -n ${ATLAS_A0_OUTPUT:-} ]]; then args+=(--out "$ATLAS_A0_OUTPUT"); fi
  python3 tests/scripts/atlas-a0.py "${args[@]}"
elif [[ $mode == --hub-profiles || $mode == --profile-create ]]; then
  # Seed with real VR, then make the approved fixture executable unavailable.
  mv -- "${registry%/vr}/bin/vr" "$scratch/seed-only-vr"
  flag=--fixture-hub-profiles-test
  if [[ $mode == --profile-create ]]; then flag=--fixture-profile-create-test; fi
  python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture "$flag"
else
  python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture
fi
cmp -- "$scratch/state-before.json" "$registry/state.json"
diff -qr -- "$scratch/plans-before" "$registry/plans"
cmp -- "$scratch/index-before" "$fixture/worktree/.git/index"
[[ $(git -C "$fixture/worktree" rev-parse HEAD) == "$head" ]]
[[ $(<"$fixture/worktree/theme.txt") == slate && ! -e "$fixture/worktree/usage.md" ]]
[[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
printf 'The worktree, index, HEAD, VR registry and saved plans are unchanged after the smoke test.\n'
if [[ $mode == --catalog || $mode == --hub-unlink || $mode == --hub-create || $mode == --hub-edit || $mode == --hub-profiles || $mode == --profile-create ]]; then
  if [[ $mode == --profile-create ]]; then
    dump_catalog >"$scratch/catalog-after.sql"
    python3 - "$scratch/catalog-before.sql" "$scratch/catalog-after.sql" "${registry%/vr}/vibegui.sqlite3" <<'PY'
from collections import Counter
import json
from pathlib import Path
import sqlite3
import sys

before, after = [Counter(Path(path).read_text().splitlines()) for path in sys.argv[1:3]]
assert not before - after
assert sorted(line.split(' VALUES(')[0] for line in (after - before).elements()) == [
    'INSERT INTO "audit_entries"', 'INSERT INTO "sync_profiles"',
]
with sqlite3.connect(Path(sys.argv[3]).as_uri() + '?mode=ro', uri=True) as db:
    db.row_factory = sqlite3.Row
    profile = db.execute('SELECT * FROM sync_profiles WHERE name = ?', ('Atlas fixture reviewed Profile',)).fetchone()
    assert profile
    assert (profile['version'], profile['delete_policy'], profile['symlink_policy'], profile['line_ending_policy'], profile['permission_policy']) == (1, 'never', 'preserve', 'lf', 'preserve')
    for column, expected in {
        'include_rules': ['docs/**', 'src/**'], 'exclude_rules': ['scratch/**'],
        'sensitive_rules': ['.env', '.env.*', '*.pem', '*.key', 'id_rsa', 'id_ed25519'],
        'required_rules': ['README.md'], 'preserved_rules': ['generated/**'], 'forbidden_rules': ['private/**'],
        'pre_hooks': ['vibegui.validate.required-entries'], 'post_hooks': ['vibegui.transform.package-manifest'],
    }.items():
        assert json.loads(profile[column + '_json']) == expected, column
    events = db.execute("SELECT details_json FROM audit_entries WHERE event_type = 'sync_profile.created'")
    assert sum(json.loads(value) == {'profileId': profile['id'], 'version': 1} for value, in events) == 1
PY
  elif [[ $mode == --hub-edit ]]; then
    python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture --fixture-hub-edit-test
    dump_catalog >"$scratch/catalog-after.sql"
    python3 - "$scratch/catalog-before.sql" "$scratch/catalog-after.sql" <<'PY'
from collections import Counter
import json
from pathlib import Path
import sqlite3
import sys

before, after = [Path(path).read_text() for path in sys.argv[1:]]
a, b = (Counter(snapshot.splitlines()) for snapshot in (before, after))
assert sorted(line.split(' VALUES(')[0] for line in (a - b).elements()) == ['INSERT INTO "project_pairs"'] * 2
assert sorted(line.split(' VALUES(')[0] for line in (b - a).elements()) == ['INSERT INTO "audit_entries"'] * 2 + ['INSERT INTO "project_pairs"'] * 2

old, new = (sqlite3.connect(':memory:') for _ in range(2))
for db, snapshot in [(old, before), (new, after)]:
    db.executescript(snapshot)
    db.row_factory = sqlite3.Row
query = 'SELECT * FROM project_pairs WHERE id = ?'
protected, free = 'hub-fixture-lumen', 'hub-fixture-free'
for hub, requested in [
    (protected, dict(name='Atlas fixture Hub rename', auto_snapshot_before_sync=0)),
    (free, dict(name='Atlas fixture Hub binding edited', source_subpath='docs/examples', sync_profile_id='hub-edit-profile')),
]:
    previous, updated = (dict(db.execute(query, (hub,)).fetchone()) for db in (old, new))
    if hub == free:
        requested['git_project_id'] = new.execute("SELECT id FROM projects WHERE name='Alternate Hub target fixture'").fetchone()[0]
        requested['default_git_identity_id'] = new.execute("SELECT id FROM git_identities WHERE name='Fixture Git identity'").fetchone()[0]
    previous.update(requested, updated_at=updated['updated_at'])
    assert updated == previous, (updated, previous)
events = new.execute("SELECT details_json FROM audit_entries WHERE event_type = 'project_pair.updated'")
assert sorted(json.loads(details).get('pairId') for details, in events) == sorted([protected, free])
PY
    for tree in hub-new-target hub-edit-target; do diff -qr -- "$scratch/$tree-before" "$fixture/$tree"; done
    cmp -- "$scratch/state-before.json" "$registry/state.json"
    diff -qr -- "$scratch/plans-before" "$registry/plans"
    [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  elif [[ $mode == --hub-create ]]; then
    python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture --fixture-hub-create-test
    dump_catalog >"$scratch/catalog-after.sql"
    python3 - "$scratch/catalog-before.sql" "$scratch/catalog-after.sql" "${registry%/vr}/vibegui.sqlite3" <<'PY'
from collections import Counter
import json
from pathlib import Path
import sqlite3
import sys

before, after = [Counter(Path(path).read_text().splitlines()) for path in sys.argv[1:3]]
assert not before - after, 'No existing data should change'
assert sorted(line.split(' VALUES(')[0] for line in (after - before).elements()) == [
    'INSERT INTO "audit_entries"', 'INSERT INTO "project_pairs"',
]
with sqlite3.connect(Path(sys.argv[3]).as_uri() + '?mode=ro', uri=True) as db:
    row = db.execute('''SELECT r.id, src.name, dst.name, profile.id, identity.name, r.sync_direction,
                              r.source_subpath, r.auto_snapshot_before_sync
                       FROM project_pairs r JOIN projects src ON r.private_project_id = src.id
                       JOIN projects dst ON r.git_project_id = dst.id
                       JOIN sync_profiles profile ON r.sync_profile_id = profile.id
                       JOIN git_identities identity ON r.default_git_identity_id = identity.id
                       WHERE r.name = ?''', ('Atlas fixture Hub creation',)).fetchone()
    assert row and row[1:] == ('Lumen fixture', 'New Hub target fixture', 'hub-shared-fixture',
                               'Fixture Git identity', 'private_to_git', 'docs/examples', 0), row
    events = db.execute("SELECT details_json FROM audit_entries WHERE event_type = 'project_pair.created'").fetchall()
    assert sum(json.loads(details).get('pairId') == row[0] for details, in events) == 1
PY
    diff -qr -- "$scratch/hub-new-target-before" "$fixture/hub-new-target"
    cmp -- "$scratch/state-before.json" "$registry/state.json"
    diff -qr -- "$scratch/plans-before" "$registry/plans"
    [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  elif [[ $mode == --hub-unlink ]]; then
    python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture --fixture-hub-unlink-test
    dump_catalog >"$scratch/catalog-after.sql"
    python3 - "$scratch/catalog-before.sql" "$scratch/catalog-after.sql" <<'PY'
from collections import Counter
from pathlib import Path
import sys

before, after = [Counter(Path(path).read_text().splitlines()) for path in sys.argv[1:]]
assert not after - before, 'No record should be inserted or modified'
expected = Counter({
    'INSERT INTO "project_pairs"': 1,
    'INSERT INTO "pair_sync_manifests"': 1,
    'INSERT INTO "pair_sync_manifest_entries"': 2,
})
for line in (before - after).elements():
    prefix, sep, values = line.partition(' VALUES(')
    assert sep and values.startswith("'hub-fixture-lumen',"), line
    expected[prefix] -= 1
assert all(count == 0 for count in expected.values()), expected
PY
    cmp -- "$scratch/state-before.json" "$registry/state.json"
    diff -qr -- "$scratch/plans-before" "$registry/plans"
    [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  else
    dump_catalog >"$scratch/catalog-after.sql"
    cmp -- "$scratch/catalog-before.sql" "$scratch/catalog-after.sql"
  fi
  diff -qr -- "$scratch/catalog-workspace-before" "$fixture/workspace"
  diff -qr -- "$scratch/catalog-worktree-before" "$fixture/worktree"
  diff -qr -- "$scratch/catalog-alt-before" "$fixture/alt-tree"
  diff -qr -- "$scratch/catalog-baselines-before" "$registry/baselines"
  diff -qr -- "$scratch/catalog-snapshots-before" "${registry%/vr}/safety-snapshots"
  if [[ $mode == --hub-edit ]]; then
    printf 'Only the two reviewed Hub Pairs and their update audits changed. Manifests, files, Git, VR and snapshots were unchanged.\n'
  elif [[ $mode == --hub-create ]]; then
    printf 'Only one reviewed Hub Pair and its creation audit were added. Files, Git, VR and snapshots were unchanged.\n'
  elif [[ $mode == --hub-unlink ]]; then
    printf 'Only the reviewed Hub Pair, its manifest and two entries were removed. Files, Git, VR and snapshots were unchanged.\n'
  elif [[ $mode == --profile-create ]]; then
    printf 'Only one Hub Profile v1 and its creation audit were added. Pair bindings, manifests, files, Git, VR and snapshots were unchanged.\n'
  elif [[ $mode == --hub-profiles ]]; then
    printf 'Profile and impact reads passed without the approved VR executable. SQLite, files, Git, VR state and snapshots were unchanged.\n'
  else
    printf 'Catalog, VR Pair details and Hub unlink previews changed no registration, manifests, files or baseline.\n'
  fi
elif [[ $mode == --register ]]; then
  python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture --fixture-registration-test
  dump_catalog >"$scratch/catalog-after.sql"
  python3 - "$scratch/catalog-before.sql" "$scratch/catalog-after.sql" <<'PY'
from collections import Counter
import sys
from pathlib import Path

before, after = [Counter(Path(path).read_text().splitlines()) for path in sys.argv[1:]]
assert not (before - after), 'An existing record changed'
inserted = list((after - before).elements())
assert len(inserted) == 1 and inserted[0].startswith('INSERT INTO "projects"'), 'Expected one project insert only'
assert 'Imported Atlas fixture' in inserted[0] and '/workspace/import-ready' in inserted[0]
PY
  cmp -- "$scratch/state-before.json" "$registry/state.json"
  diff -qr -- "$scratch/plans-before" "$registry/plans"
  diff -qr -- "$scratch/catalog-workspace-before" "$fixture/workspace"
  diff -qr -- "$scratch/catalog-worktree-before" "$fixture/worktree"
  diff -qr -- "$scratch/catalog-baselines-before" "$registry/baselines"
  diff -qr -- "$scratch/registration-snapshots-before" "${registry%/vr}/safety-snapshots"
  [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  printf 'Registration added exactly one isolated catalog row. Files, Git, VR and snapshots were unchanged.\n'
elif [[ $mode == --metadata ]]; then
  python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture --fixture-metadata-test
  dump_catalog >"$scratch/catalog-after.sql"
  python3 - "$scratch/catalog-before.sql" "$scratch/catalog-after.sql" <<'PY'
from collections import Counter
from pathlib import Path
import json
import sqlite3
import sys

old, new = (Path(path).read_text() for path in sys.argv[1:])
before, after = (Counter(doc.splitlines()) for doc in (old, new))
for difference in (before - after, after - before):
    rows = list(difference.elements())
    assert len(rows) == 1 and rows[0].startswith('INSERT INTO "projects"'), 'Expected one changed project row only'

def row(dump):
    with sqlite3.connect(':memory:') as db:
        db.executescript(dump)
        db.row_factory = sqlite3.Row
        return dict(db.execute('SELECT * FROM projects').fetchone())

previous, updated = (row(doc) for doc in (old, new))
assert previous['name'] == 'Lumen fixture'
assert updated['name'] == 'Renamed Atlas fixture'
assert json.loads(updated['labels_json']) == ['blue', 'reviewed']
assert updated['favorite'] == 1
assert {k for k in previous if previous[k] != updated[k]} <= {'name','labels_json','favorite','updated_at'}
PY
  cmp -- "$scratch/state-before.json" "$registry/state.json"
  diff -qr -- "$scratch/plans-before" "$registry/plans"
  diff -qr -- "$scratch/catalog-workspace-before" "$fixture/workspace"
  diff -qr -- "$scratch/catalog-worktree-before" "$fixture/worktree"
  diff -qr -- "$scratch/catalog-baselines-before" "$registry/baselines"
  diff -qr -- "$scratch/registration-snapshots-before" "${registry%/vr}/safety-snapshots"
  [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  printf 'Metadata updated exactly one isolated project row. Paths, files, Git, VR and snapshots were unchanged.\n'
elif [[ $mode == --relocate ]]; then
  python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture --fixture-relocation-test
  dump_catalog >"$scratch/catalog-after.sql"
  python3 - "$scratch/catalog-before.sql" "$scratch/catalog-after.sql" <<'PY'
from pathlib import Path
import sqlite3
import sys


def database(path):
    db = sqlite3.connect(':memory:')
    db.executescript(Path(path).read_text())
    db.row_factory = sqlite3.Row
    return db


before, after = map(database, sys.argv[1:])
previous, relocated = (dict(db.execute("SELECT * FROM projects WHERE name = 'Lumen fixture'").fetchone()) for db in (before, after))
assert previous['path'].endswith('/workspace/private')
assert relocated['path'].endswith('/moved/private')
assert relocated['path'] == relocated['path_key'] == relocated['scan_path_key']
assert after.execute('SELECT display_name FROM workspace_roots WHERE id = ?', (relocated['workspace_root_id'],)).fetchone()[0] == 'Relocation workspace'
assert relocated['manually_configured'] and not relocated['missing']
assert {k for k in previous if previous[k] != relocated[k]} <= {
    'workspace_root_id', 'path', 'path_key', 'scan_path_key', 'missing', 'manually_configured',
    'updated_at', 'last_modified_at', 'last_indexed_at', 'size_bytes', 'git_status_json', 'vv_status_json', 'remote_status_json'
}
for db in before, after:
    db.execute('DELETE FROM projects WHERE id = ?', (previous['id'],))
assert list(before.iterdump()) == list(after.iterdump()), 'Another record changed'
PY
  cmp -- "$scratch/state-before.json" "$registry/state.json"
  diff -qr -- "$scratch/plans-before" "$registry/plans"
  diff -qr -- "$scratch/catalog-workspace-before" "$fixture/workspace"
  diff -qr -- "$scratch/catalog-worktree-before" "$fixture/worktree"
  diff -qr -- "$scratch/catalog-baselines-before" "$registry/baselines"
  diff -qr -- "$scratch/registration-snapshots-before" "${registry%/vr}/safety-snapshots"
  for name in moved duplicate escape; do diff --no-dereference -qr -- "$scratch/$name-before" "$fixture/$name"; done
  [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  printf 'Relocation updated one isolated catalog row. Workspaces, files, Git, VR and snapshots were unchanged.\n'
elif [[ $mode == --visibility ]]; then
  python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture --fixture-visibility-test
  dump_catalog >"$scratch/catalog-after.sql"
  python3 - "$scratch/catalog-before.sql" "$scratch/catalog-after.sql" <<'PY'
from pathlib import Path
import sqlite3
import sys

def dump_without_project_timestamp(path):
    with sqlite3.connect(':memory:') as db:
        db.executescript(Path(path).read_text())
        db.execute("UPDATE projects SET updated_at = created_at WHERE name = 'Lumen fixture'")
        return set(db.iterdump())

assert dump_without_project_timestamp(sys.argv[1]) == dump_without_project_timestamp(sys.argv[2])
PY
  cmp -- "$scratch/state-before.json" "$registry/state.json"
  diff -qr -- "$scratch/plans-before" "$registry/plans"
  diff -qr -- "$scratch/catalog-workspace-before" "$fixture/workspace"
  diff -qr -- "$scratch/catalog-worktree-before" "$fixture/worktree"
  diff -qr -- "$scratch/catalog-baselines-before" "$registry/baselines"
  diff -qr -- "$scratch/registration-snapshots-before" "${registry%/vr}/safety-snapshots"
  [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  printf 'Visibility changed only the isolated catalog flag. Files, Git, VR and snapshots were unchanged.\n'
fi
if [[ ${3:-} == --handoff ]]; then
  python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture --fixture-write-test "$fixture"
  cmp -- "$scratch/index-before" "$fixture/worktree/.git/index"
  [[ $(git -C "$fixture/worktree" rev-parse HEAD) == "$head" ]]
  [[ $(<"$fixture/worktree/theme.txt") == iris && $(<"$fixture/worktree/usage.md") == usage ]]
  [[ ! -e "$fixture/worktree/.env" && ! -e "$fixture/worktree/scratch" ]]
  [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  cmp -- "$scratch/orbit-index-before" "$fixture/orbit-tree/.git/index"
  [[ $(git -C "$fixture/orbit-tree" rev-parse HEAD) == "$orbit_head" ]]
  [[ $(<"$fixture/orbit-tree/conflict.txt") == 'target edit' && ! -e "$fixture/orbit-tree/would-copy.txt" ]]
  cmp -- "$scratch/atlas-accounts-before.json" "$registry/git-accounts.json"
  printf 'Isolated Lumen handoff recorded a separate Final diff; Orbit conflict blocked the entire copy. Neither index, HEAD, nor offline account records changed.\n'
elif [[ $mode == --exclude || $mode == --pair-directory ]]; then
  if [[ $mode == --pair-directory ]]; then
    flag=--fixture-pair-directory-test
    expected_rule='docs/**'
  else
    flag=--fixture-exclude-test
    expected_rule='scratch/'
  fi
  python3 tests/scripts/atlas-r0.py --driver "$base" --desktop "$app" --desktop-fixture "$flag" "$fixture"
  dump_catalog >"$scratch/catalog-after.sql"
  cmp -- "$scratch/catalog-before.sql" "$scratch/catalog-after.sql"
  diff -qr -- "$scratch/workspace-before" "$fixture/workspace"
  diff -qr -- "$scratch/worktree-before" "$fixture/worktree"
  diff -qr -- "$scratch/orbit-tree-before" "$fixture/orbit-tree"
  diff -qr -- "$scratch/snapshots-before" "${registry%/vr}/safety-snapshots"
  diff -qr -- "$scratch/baselines-before" "$registry/baselines"
  diff -qr -- "$scratch/plans-before" "$registry/plans"
  [[ -z $(find "$VIBE_HOME" "$VIBEREMOTE_HOME" -mindepth 1 -print -quit) ]]
  python3 - "$scratch/state-before.json" "$registry/state.json" "$expected_rule" <<'PY'
import json
from pathlib import Path
import sys

before, after = [json.loads(Path(name).read_text()) for name in sys.argv[1:3]]
assert after['revision'] == before['revision'] + 1
pair = lambda state, name: next(p for p in state['pairs'] if p['name'] == name)
assert pair(after, 'orbit') == pair(before, 'orbit')
old, new = (pair(state, 'lumen') for state in (before, after))
assert new['id'] == old['id'] and new['profileId'] != old['profileId']
assert new['version'] == old['version'] + 1
assert {k for k in set(old) | set(new) if old.get(k) != new.get(k)} <= {'profileId', 'updatedAt', 'version'}
profiles = {p['id']: p for p in after['profiles']}
assert all(profiles[p['id']] == p for p in before['profiles'])
assert len(profiles) == len(before['profiles']) + 1
old_rules = profiles[old['profileId']]['rules']
assert profiles[new['profileId']]['rules'] == {**old_rules, 'exclude': [*old_rules['exclude'], sys.argv[3]]}
PY
  printf 'Isolated exclude changed only the selected Pair profile. Workspace files, Git trees/index/HEAD, saved plans, baselines and snapshot storage were unchanged.\n'
fi
