import assert from "node:assert/strict";
import {
  copyFileSync,
  mkdirSync,
  readdirSync,
  renameSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import { backup, DatabaseSync } from "node:sqlite";
import { URL } from "node:url";

const database = "vibegui.sqlite3";
const settingsKey = "pilot.before_upgrade";

function readDb(path, check) {
  const db = new DatabaseSync(path, { readOnly: true });
  try {
    assert.equal(
      db.prepare("PRAGMA integrity_check").get().integrity_check,
      "ok",
    );
    return check(db);
  } finally {
    db.close();
  }
}

const schema = (db) =>
  db.prepare("SELECT MAX(version) AS version FROM schema_migrations").get()
    .version;

function createV8(path) {
  const db = new DatabaseSync(path);
  try {
    db.exec("CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY)");
    const dir = new URL("../../src-tauri/migrations/", import.meta.url);
    const migrations = readdirSync(dir).sort().slice(0, 8);
    assert.equal(migrations.length, 8);
    for (const [i, name] of migrations.entries()) {
      assert.ok(name.startsWith(`${String(i + 1).padStart(4, "0")}_`));
      db.exec(readFileSync(new URL(name, dir), "utf8"));
      db.prepare("INSERT INTO schema_migrations(version) VALUES (?)").run(
        i + 1,
      );
    }
    db.prepare(
      "INSERT INTO app_settings(key,value_json,updated_at) VALUES (?, 'true', '2026-01-01T00:00:00Z')",
    ).run(settingsKey);
  } finally {
    db.close();
  }
}

export async function rehearsePilotRollback({
  root,
  home,
  binary,
  historical,
  withApp,
}) {
  const gui = join(home, "gui");
  const active = join(gui, database);
  const currentSchema = readDb(active, schema);
  renameSync(gui, join(root, "clean-candidate"));

  // Generate the baseline with the actual older binary and production IPC.
  async function addWorkspace(invoke, name) {
    const path = join(root, name);
    mkdirSync(path);
    writeFileSync(join(path, "original.txt"), name);
    return invoke("create_workspace_root", {
      input: {
        name,
        path,
        type: "private",
        platform: "linux",
        scanDepth: 2,
        followSymlinks: false,
        excludePatterns: [],
        enabled: true,
      },
    });
  }
  const workspaces = async (invoke) =>
    (await invoke("list_workspace_roots")).map(({ id }) => id);
  let before;
  await withApp(historical, async (invoke) => {
    before = await addWorkspace(invoke, "before-upgrade");
    assert.deepEqual(await workspaces(invoke), [before.id]);
  });
  const oldSchema = readDb(active, schema);
  assert.ok(Number.isInteger(oldSchema) && oldSchema <= currentSchema);
  const snapshot = join(root, "known-good.sqlite3");
  const db = new DatabaseSync(active, { readOnly: true });
  try {
    await backup(db, snapshot);
  } finally {
    db.close();
  }
  assert.equal(readDb(snapshot, schema), oldSchema);
  const originalSnapshot = readFileSync(snapshot);
  renameSync(gui, join(root, "historical-baseline"));
  mkdirSync(gui, { mode: 0o700 });
  copyFileSync(snapshot, active);
  let after;
  await withApp(binary, async (invoke) => {
    assert.deepEqual(await workspaces(invoke), [before.id]);
    after = await addWorkspace(invoke, "after-upgrade");
    assert.deepEqual(
      new Set(await workspaces(invoke)),
      new Set([before.id, after.id]),
    );
  });
  assert.equal(readDb(active, schema), currentSchema);
  const savedCandidate = join(root, "upgraded-candidate");
  renameSync(gui, savedCandidate);
  mkdirSync(gui, { mode: 0o700 });
  copyFileSync(snapshot, active); // Never reuse the upgraded WAL/SHM.
  await withApp(historical, async (invoke) => {
    assert.deepEqual(await workspaces(invoke), [before.id]);
  });
  assert.equal(readDb(active, schema), oldSchema);
  assert.deepEqual(readFileSync(snapshot), originalSnapshot);
  assert.equal(
    readDb(
      join(savedCandidate, database),
      (conn) =>
        conn
          .prepare("SELECT COUNT(*) AS count FROM workspace_roots WHERE id = ?")
          .get(after.id).count,
    ),
    1,
  );
  for (const name of ["before-upgrade", "after-upgrade"]) {
    assert.equal(readFileSync(join(root, name, "original.txt"), "utf8"), name);
  }
  console.log(
    `PASS historical binary → candidate → historical with standalone data rollback (schema ${oldSchema} → ${currentSchema} → ${oldSchema})`,
  );

  // Exercise real packaged migration even when the cached older build already
  // has the current schema. This fixture is not a historical installation.
  renameSync(gui, join(root, "historical-restored"));
  mkdirSync(gui, { mode: 0o700 });
  createV8(active);
  await withApp(binary, async (invoke) => {
    await invoke("get_app_info");
  });
  assert.ok(currentSchema > 8);
  assert.equal(readDb(active, schema), currentSchema);
  const migrationDir = join(gui, "backups/migrations");
  const backups = readdirSync(migrationDir);
  assert.equal(backups.length, 1);
  assert.match(backups[0], /^vibegui-schema-8-pre-upgrade-.+\.sqlite3$/);
  const restoredV8 = join(root, "restored-v8.sqlite3");
  copyFileSync(join(migrationDir, backups[0]), restoredV8);
  readDb(restoredV8, (conn) => {
    assert.equal(schema(conn), 8);
    assert.equal(
      conn
        .prepare("SELECT value_json FROM app_settings WHERE key = ?")
        .get(settingsKey).value_json,
      "true",
    );
  });
  console.log(
    `PASS candidate migration from synthetic v8 to v${currentSchema} and standalone v8 backup readback`,
  );
}
