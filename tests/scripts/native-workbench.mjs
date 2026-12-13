// Real Tauri/WebKitGTK smoke. Only called by the isolated native smoke script.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { rehearsePilotRollback } from "./native-pilot-rollback.mjs";

const {
  VIBE_NATIVE_ROOT: root,
  VIBE_NATIVE_BINARY: binary,
  VIBE_NATIVE_PYTHON: python,
  VIBE_NATIVE_HISTORICAL: historical,
  VIBE_NATIVE_PORT: port,
  VIBE_HOME: home,
} = process.env;
if (![root, binary, python, port, home].every(Boolean))
  throw new Error("Use verify-native-workbench.sh");
const base = `http://127.0.0.1:${port}`;
const sleep = (delay = 150) =>
  new Promise((resolve) => globalThis.setTimeout(resolve, delay));

// A second tool, from the documented descriptor only (no app changes or rebuild).
const manifestPath = join(home, "gui/local-tools/python-json.json");
const inputPath = join(root, "sample input.json");
const sample = '{"z":2,"a":1}\n';
writeFileSync(inputPath, sample);
const manifest = {
  schemaVersion: 1,
  id: "python-json",
  label: "Python standard JSON tool",
  executable: python,
  versionArgs: ["--version"],
  acceptedVersions: [
    execFileSync(python, ["--version"], { encoding: "utf8" }).trim(),
  ],
  operations: [
    {
      id: "sort-keys",
      label: "Sort JSON keys",
      args: ["-I", "-m", "json.tool", "--sort-keys"],
    },
  ],
};
writeFileSync(manifestPath, JSON.stringify(manifest));

async function request(path, method = "GET", body) {
  const response = await globalThis.fetch(`${base}${path}`, {
    method,
    signal: globalThis.AbortSignal.timeout(15_000),
    ...(body
      ? {
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(body),
        }
      : {}),
  });
  const { value } = await response.json();
  if (!response.ok || value?.error)
    throw new Error(`WebDriver ${path}: ${value?.error} ${value?.message}`);
  return value;
}

async function waitFor(action, label) {
  for (let i = 0; i < 65; i += 1) {
    const value = await action();
    if (value) return value;
    await sleep();
  }
  throw new Error(`Timed out: ${label}`);
}

await waitFor(async () => {
  try {
    return (await request("/status"))?.ready;
  } catch {
    return false;
  }
}, "driver startup");
let path;
async function openApp(executable) {
  const session = await request("/session", "POST", {
    capabilities: {
      alwaysMatch: {
        "webkitgtk:browserOptions": { binary: executable, args: [] },
      },
    },
  });
  path = `/session/${session.sessionId}`;
}
const closeApp = () => request(path, "DELETE");
const evaluate = (script, ...args) =>
  request(`${path}/execute/sync`, "POST", { script, args });
const visible = (text) =>
  evaluate("return document.body?.innerText.includes(arguments[0])", text);
const click = (name) =>
  evaluate(
    "const b = [...document.querySelectorAll('button')].find(x => x.textContent.trim() === arguments[0]); if (!b || b.disabled) return false; b.click(); return true",
    name,
  );
const input = (...args) =>
  execFileSync("xdotool", args, { stdio: "ignore", timeout: 4000 });
const invoke = async (command, args) => {
  const packet = await evaluate(
    "return window.__TAURI_INTERNALS__.invoke(arguments[0], arguments[1]);",
    command,
    args,
  );
  assert.equal(
    packet.ok,
    true,
    `${command} failed: ${packet.error?.code ?? "no response"}`,
  );
  return packet.data;
};
const change = (label, value) =>
  evaluate(
    `
  const field = [...document.querySelectorAll('label')].find(x => x.textContent.trim() === arguments[0])?.querySelector('input');
  if (!field) return false;
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(field, arguments[1]);
  field.dispatchEvent(new Event('input', {bubbles:true}));
  return true;
`,
    label,
    value,
  );
const nativeWindow = (title) =>
  execFileSync("xdotool", ["search", "--name", title], { encoding: "utf8" })
    .trim()
    .split(/\s+/)
    .at(-1);
const focusedTitle = () => {
  const tree = JSON.parse(
    execFileSync("swaymsg", ["-t", "get_tree", "-r"], { encoding: "utf8" }),
  );
  const find = (node) =>
    node.focused
      ? node.name
      : [...node.nodes, ...node.floating_nodes].map(find).find(Boolean);
  return find(tree);
};

await openApp(binary);
try {
  await waitFor(
    () =>
      evaluate(
        "return Boolean(window.__TAURI_INTERNALS__ && document.body?.innerText.includes('VibeHub'))",
      ),
    "native VibeHub startup",
  );
  const version = await evaluate(
    "return window.__TAURI_INTERNALS__.invoke('get_app_info').then(x => x.data?.appVersion)",
  );
  assert.ok(version, "production Tauri IPC did not respond");
  console.log(`PASS native WebKitGTK app and production IPC (${version})`);
  await waitFor(
    () =>
      evaluate(
        "return Boolean(document.querySelector('main.relay-content h1') && !document.querySelector('.sidebar'))",
      ),
    "independent Relay home",
  );
  await evaluate("location.hash = '/tools';");
  await waitFor(() => visible(manifest.label), "dynamic descriptor discovery");
  assert.equal(
    await click("Sort JSON keys…"),
    false,
    "unapproved tool exposed an executable action",
  );
  assert.equal(await click("Review and enable for this session"), true);
  await waitFor(
    () => focusedTitle()?.includes("enable local CLI"),
    "native trusted-program dialog",
  );
  const approval = nativeWindow("^VibeHub: enable local CLI$");
  input("windowfocus", "--sync", approval);
  // GTK's order is Cancel, then OK. Target the isolated native dialog.
  input("key", "--window", approval, "Tab", "Tab", "Return");
  await waitFor(async () => {
    const error = await evaluate(
      "return document.querySelector('section[aria-label=\"Local CLI descriptors\"] [role=alert]')?.textContent ?? null",
    );
    if (error) throw new Error(`Local tool: ${error}`);
    return visible("Disable local tool");
  }, "native approval and real version probe");
  console.log("PASS local descriptor trust through native approval");

  assert.equal(await click("Sort JSON keys…"), true);
  await waitFor(
    () => focusedTitle()?.includes("choose JSON"),
    "native JSON file chooser",
  );
  const picker = nativeWindow("^VibeHub: choose JSON");
  input("windowfocus", "--sync", picker);
  input("key", "--window", picker, "ctrl+l");
  await sleep(450);
  input("type", "--window", picker, "--", inputPath);
  await sleep(600);
  input("key", "--window", picker, "Return");
  await sleep(600);
  if (focusedTitle()?.includes("choose JSON")) {
    input("key", "--window", picker, "alt+o");
  }
  const output = await waitFor(
    () =>
      evaluate(
        "return document.querySelector('[aria-label=\"Local JSON result\"]')?.textContent ?? null",
      ),
    "production JSON result",
  );
  assert.deepEqual(Object.keys(JSON.parse(output)), ["a", "z"]);
  assert.equal(readFileSync(inputPath, "utf8"), sample);
  assert.equal(await click("Disable local tool"), true);
  await waitFor(() => visible("Not enabled"), "local tool disabled");
  assert.equal(await click("Sort JSON keys…"), false);
  console.log(
    "PASS descriptor-only Python JSON operation, native file picker, and disable",
  );

  const workspacePath = join(root, "workspace");
  const projectPath = join(workspacePath, "native fixture");
  mkdirSync(projectPath, { recursive: true });
  writeFileSync(join(projectPath, "sample.txt"), "native VV fixture\n");
  const vv = join(home, "bin/vv");
  execFileSync(vv, ["init"], { cwd: projectPath, stdio: "ignore" });
  const tools = await invoke("refresh_tools", { toolId: "vv" });
  assert.ok(
    tools.some((entry) => entry.id === "vv" && entry.health === "healthy"),
  );
  const workspace = await invoke("create_workspace_root", {
    input: {
      name: "Native Workspace",
      path: workspacePath,
      type: "private",
      platform: "linux",
      scanDepth: 2,
      followSymlinks: false,
      excludePatterns: [],
      enabled: true,
    },
  });
  const project = await invoke("add_project", {
    input: {
      workspaceRootId: workspace.id,
      name: "Native Fixture",
      path: projectPath,
    },
  });
  await evaluate(
    "location.hash = '/?projectId=' + encodeURIComponent(arguments[0]);",
    project.id,
  );
  await waitFor(
    () => visible("Reviewed local changes"),
    "native Relay home with a project",
  );
  const inventory = await invoke("read_relay", { request: { kind: "tools" } });
  assert.equal(inventory.kind, "tools");
  assert.equal(
    inventory.data.rows.find((row) => row.id === "vv").cached.health,
    "healthy",
  );
  await waitFor(
    () => visible("Check Pair registry"),
    "registered desktop project",
  );
  assert.equal(await click("Inspect saved versions"), true);
  await waitFor(
    () => visible("VibeVersion archive diagnostics"),
    "Relay catalog read",
  );
  assert.equal(existsSync(join(projectPath, "VERSION")), false);
  assert.equal(await click("Open offline simulation"), true);
  await waitFor(
    () => visible("Offline simulation"),
    "native Relay mock isolation",
  );
  assert.equal(await click("Return to desktop Relay"), true);
  console.log(
    "PASS native Relay desktop inventory, archive diagnosis, and independent offline simulation",
  );
  await evaluate(
    "location.hash = '/snapshots?projectId=' + encodeURIComponent(arguments[0]);",
    project.id,
  );
  await waitFor(() => visible("Review local save"), "project-scoped snapshots");
  assert.equal(await change("Version tag", "pilot-smoke"), true);
  assert.equal(await change("Save message", "Native local-only smoke"), true);
  assert.equal(await click("Review local save"), true);
  await waitFor(() => visible("Full reviewed file list"), "native VV review");
  assert.equal(
    existsSync(join(projectPath, "VERSION")),
    false,
    "review unexpectedly wrote VERSION",
  );
  assert.equal(await click("Confirm and save local ZIP"), true);
  await waitFor(
    () => visible("Saved and confirmed in the index and VERSION"),
    "native VV apply and readback",
  );
  assert.equal(
    readFileSync(join(projectPath, "VERSION"), "utf8"),
    "pilot-smoke\n",
  );
  console.log(
    "PASS native VV review, explicit confirmation, and archive/index/VERSION readback",
  );
  await evaluate(
    "location.hash = '/relay?projectId=' + encodeURIComponent(arguments[0]);",
    project.id,
  );
  await waitFor(() => visible("Save a local version"), "Relay VV action");
  assert.equal(await click("Save a local version"), true);
  assert.equal(await change("Version tag", "relay-smoke"), true);
  assert.equal(await change("Save message", "Relay reviewed local save"), true);
  assert.equal(await click("Review local save"), true);
  await waitFor(() => visible("Full reviewed file list"), "Relay VV review");
  assert.equal(
    readFileSync(join(projectPath, "VERSION"), "utf8"),
    "pilot-smoke\n",
  );
  assert.equal(await click("Confirm and save local ZIP"), true);
  await waitFor(
    () => visible("Save a local version · Applied and verified"),
    "Relay local receipt",
  );
  assert.equal(
    readFileSync(join(projectPath, "VERSION"), "utf8"),
    "relay-smoke\n",
  );
  assert.equal(await click("Journal"), true);
  await waitFor(
    () => visible("Save a local version · Applied and verified"),
    "Relay Journal receipt",
  );
  console.log("PASS native Relay reviewed VV save and Journal receipt");

  const vr = await invoke("refresh_tools", { toolId: "vr" });
  assert.ok(vr.some((tool) => tool.id === "vr" && tool.health === "healthy"));
  const source = join(workspacePath, "Native Handoff");
  const worktree = join(root, "relay worktree");
  mkdirSync(source);
  writeFileSync(join(source, "handoff.txt"), "local review sample\n");
  const handoff = await invoke("add_project", {
    input: {
      workspaceRootId: workspace.id,
      name: "Native Handoff",
      path: source,
    },
  });
  const createdPair = await invoke("vr_core", {
    operation: "project.init",
    id: null,
    direction: null,
    options: {
      name: "native-handoff",
      private: source,
      git: worktree,
      confirm: true,
    },
  });
  await evaluate(
    "location.hash = '/relay?projectId=' + encodeURIComponent(arguments[0]);",
    handoff.id,
  );
  // The project is selected by the route; return from Journal to the Desk.
  await click("Desk");
  await waitFor(() => visible("Native Handoff"), "Relay Handoff project");
  await waitFor(
    () => visible("Check Pair registry"),
    "native Relay Pair registry",
  );
  assert.equal(await click("Check Pair registry"), true);
  await waitFor(() => visible("Open handoff"), "native Relay handoff entry");
  assert.equal(await click("Open handoff"), true);
  await waitFor(
    () => visible("Prepare Private → Git plan"),
    "native Relay saved plan entry",
  );
  assert.equal(await click("Prepare Private → Git plan"), true);
  await waitFor(
    () => visible("Confirm Private → Git copy"),
    "native Relay saved plan review",
  );
  assert.equal(existsSync(join(worktree, "handoff.txt")), false);
  assert.equal(await click("Confirm Private → Git copy"), true);
  await waitFor(
    () => visible("Final diff pending"),
    "native Relay copy readback",
  );
  assert.equal(
    readFileSync(join(worktree, "handoff.txt"), "utf8"),
    "local review sample\n",
  );
  assert.equal(await click("Read Final diff"), true);
  await waitFor(() => visible("Untracked paths"), "native Relay Final diff");
  assert.equal(await click("Record Final diff review"), false);
  assert.equal(
    await evaluate(
      `const checkbox=document.querySelector('[aria-label="Desktop handoff"] input[type=checkbox]'); if (!checkbox) return false; checkbox.click(); return true;`,
    ),
    true,
  );
  assert.equal(await click("Record Final diff review"), true);
  await waitFor(
    () => visible("Final diff recorded. No Git publication performed."),
    "native Relay handoff receipt",
  );
  console.log(
    "PASS native Relay approved handoff, separate untracked review and final receipt",
  );
  const worktreeConfig = readFileSync(join(worktree, ".git/config"), "utf8");
  assert.equal(await click("Open Pair author"), true);
  assert.equal(await click("Manage author templates"), true);
  await waitFor(
    () => visible("Add author template"),
    "native Git authors view",
  );
  assert.equal(await click("Add author template"), true);
  assert.equal(await change("Template label", "Native Author"), true);
  assert.equal(await change("Author name", "Sample author"), true);
  assert.equal(
    await change("Author email", "sample-author@example.invalid"),
    true,
  );
  assert.equal(await click("Save author template"), true);
  assert.equal(await click("Back to Desk"), true);
  await waitFor(
    () => visible("Check Pair registry"),
    "native author target selection",
  );
  assert.equal(await click("Check Pair registry"), true);
  await waitFor(() => visible("Open Pair author"), "native Pair author entry");
  assert.equal(await click("Open Pair author"), true);
  assert.equal(
    await evaluate(
      `const input=document.querySelector('[aria-label="Pair author"] select'); if (!input||input.options.length < 2) return false; input.value=input.options[1].value;input.dispatchEvent(new Event('change',{bubbles:true}));return true;`,
    ),
    true,
  );
  assert.equal(await click("Review author binding"), true);
  await waitFor(
    () => visible("Review one Pair author"),
    "native author review",
  );
  assert.equal(await click("Confirm Pair author change"), true);
  await waitFor(
    () => visible("Pair author change read back in VibeRemote."),
    "native author readback",
  );
  assert.equal(await click("Review author removal"), true);
  await waitFor(
    () => visible("Review one Pair author"),
    "native author removal review",
  );
  assert.equal(await click("Confirm Pair author change"), true);
  await waitFor(
    () => visible("Pair author change read back in VibeRemote."),
    "native author removal readback",
  );
  assert.equal(
    readFileSync(join(worktree, ".git/config"), "utf8"),
    worktreeConfig,
  );
  assert.equal(await click("Journal"), true);
  await waitFor(
    () => visible("Pair author change · Applied and verified"),
    "native author Journal receipt",
  );
  console.log(
    "PASS native Git author template, reviewed binding, unbind and unchanged repository config",
  );

  // Seed metadata in the disposable VR store; do not register or verify any real account.
  const pairId = createdPair.pair.id;
  execFileSync(
    "git",
    [
      "-C",
      worktree,
      "remote",
      "add",
      "origin",
      "https://github.com/relay-fixture/project",
    ],
    { stdio: "ignore" },
  );
  const ghPath = join(home, "bin", "gh");
  const ghCalls = join(root, "route-gh-calls");
  const apiCalls = join(root, "route-api-calls");
  writeFileSync(
    ghPath,
    `#!/usr/bin/bash
set -eu
case "$*" in
  --version) echo 'gh version 2.80.0' ;;
  'config get user --host github.com') echo fixture-personal ;;
  'auth token --hostname github.com --user fixture-work')
    [[ -z \${GH_TOKEN+x} && -z \${GITHUB_TOKEN+x} ]]
    printf 'work\\n' >> '${ghCalls}'
    echo fixture_only_token ;;
  'auth token --hostname github.com --user fixture-renamed')
    printf 'renamed\\n' >> '${ghCalls}'
    echo fixture_renamed_token ;;
  *) exit 1 ;;
esac
`,
    { mode: 0o700 },
  );
  writeFileSync(
    join(root, "github-user-fixture"),
    `#!/usr/bin/bash
set -eu
[[ " $* " == *' https://api.github.com/user '* && " $* " == *' @- '* && "$*" != *fixture_*_token* ]]
IFS= read -r auth
printf 'user\\n' >> '${apiCalls}'
case "$auth" in
  'Authorization: Bearer fixture_only_token') printf '{"id":202,"login":"fixture-work"}\\n200' ;;
  'Authorization: Bearer fixture_renamed_token') printf '{"id":101,"login":"fixture-renamed"}\\n200' ;;
  *) exit 1 ;;
esac
`,
    { mode: 0o700 },
  );
  const fixtureRegistry = join(home, "vr", "git-accounts.json");
  const registry = JSON.parse(readFileSync(fixtureRegistry, "utf8"));
  const account = (alias, githubId) => ({
    alias,
    login: `fixture-${alias}`,
    githubId,
    ghPath,
    revision: "fixture",
  });
  registry.accounts = {
    personal: account("personal", 101),
    work: account("work", 202),
  };
  registry.routes = ["fetch", "push"].map((direction) => ({
    id: randomUUID(),
    pairId,
    remote: "origin",
    direction,
    account: "personal",
    githubId: 101,
    owner: "relay-fixture",
    repository: "project",
    endpointHash: "fixture",
    gitRoot: worktree,
    gitDirIdentity: "fixture",
  }));
  writeFileSync(fixtureRegistry, JSON.stringify(registry));
  const routeTarget = {
    projectId: handoff.id,
    pairId,
    remote: "origin",
    direction: "push",
  };
  const bindReview = await invoke("relay_route", {
    request: { kind: "preview", ...routeTarget, account: "work" },
  });
  assert.equal(bindReview.data.proposed.subject, "202");
  assert.equal(bindReview.data.confirmationId, null);
  assert.equal(bindReview.data.requiresOnlineVerification, true);
  assert.ok(bindReview.data.unavailableReason);
  const gh = await invoke("refresh_tools", { toolId: "gh" });
  assert.ok(gh.some((tool) => tool.id === "gh" && tool.health === "healthy"));
  const previewBind = async () => {
    const preview = await invoke("relay_route", {
      request: { kind: "preview", ...routeTarget, account: "work" },
    });
    assert.ok(preview.data.confirmationId);
    assert.equal(preview.data.unavailableReason, null);
    const { projectId, pairId } = routeTarget;
    return {
      kind: "confirm-bind",
      projectId,
      pairId,
      confirmationId: preview.data.confirmationId,
      verifyOnline: true,
    };
  };
  const confirm = await previewBind();
  const route = (request) => invoke("relay_route", { request });
  assert.equal(
    (await route({ ...confirm, verifyOnline: false })).kind,
    "rejected",
  );
  assert.equal(
    (await route({ ...confirm, projectId: "another-project" })).kind,
    "rejected",
  );
  const { verifyOnline, ...bindApproval } = confirm;
  assert.equal(verifyOnline, true);
  assert.equal(
    (await route({ ...bindApproval, kind: "confirm-unbind" })).kind,
    "rejected",
  );
  assert.equal(existsSync(ghCalls), false);
  assert.equal(existsSync(apiCalls), false);
  assert.deepEqual(JSON.parse(readFileSync(fixtureRegistry, "utf8")), registry);

  const gitConfigPath = join(worktree, ".git/config");
  const configBefore = readFileSync(gitConfigPath, "utf8");
  execFileSync("git", [
    "-C",
    worktree,
    "remote",
    "set-url",
    "--push",
    "origin",
    "https://github.com/relay-fixture/other",
  ]);
  assert.equal((await route(confirm)).kind, "rejected");
  assert.equal(existsSync(ghCalls), false);
  assert.equal(existsSync(apiCalls), false);
  writeFileSync(gitConfigPath, configBefore);
  assert.equal((await route(confirm)).kind, "rejected");

  const ghReview = await previewBind();
  const originalGh = readFileSync(ghPath, "utf8");
  writeFileSync(ghPath, `${originalGh}\n# changed after review\n`);
  assert.equal((await route(ghReview)).kind, "rejected");
  assert.equal(existsSync(ghCalls), false);
  assert.equal(existsSync(apiCalls), false);
  writeFileSync(ghPath, originalGh);

  const retry = await previewBind();
  const applied = await route(retry);
  assert.equal(applied.kind, "bound");
  assert.equal(applied.data.remotes[0].push.account.alias, "work");
  assert.equal(applied.data.remotes[0].fetch.account.alias, "personal");
  assert.equal(applied.data.remotes[0].push.status, "bound");
  assert.equal((await route(retry)).kind, "rejected");
  assert.equal(readFileSync(ghCalls, "utf8"), "work\n");
  assert.equal(readFileSync(apiCalls, "utf8"), "user\n");
  const boundRegistry = JSON.parse(readFileSync(fixtureRegistry, "utf8"));
  assert.deepEqual(boundRegistry.accounts, registry.accounts);
  assert.deepEqual(boundRegistry.authors, registry.authors);
  assert.equal(boundRegistry.routes.length, registry.routes.length);
  assert.deepEqual(
    boundRegistry.routes.find((r) => r.direction === "fetch"),
    registry.routes[0],
  );
  assert.equal(readFileSync(gitConfigPath, "utf8"), configBefore);
  const unchanged = await route({
    kind: "preview",
    ...routeTarget,
    account: "work",
  });
  assert.equal(unchanged.data.changed, false);
  assert.equal(unchanged.data.confirmationId, null);
  const unlink = await invoke("relay_route", {
    request: { kind: "preview", ...routeTarget },
  });
  const unlinkArgs = {
    kind: "confirm-unbind",
    projectId: handoff.id,
    pairId,
    confirmationId: unlink.data.confirmationId,
  };
  const result = await invoke("relay_route", { request: unlinkArgs });
  assert.equal(result.kind, "unbound");
  assert.equal(result.data.remotes[0].push.account, null);
  assert.equal(result.data.remotes[0].fetch.account.alias, "personal");
  const after = JSON.parse(readFileSync(fixtureRegistry, "utf8"));
  assert.deepEqual(after, { ...registry, routes: [registry.routes[0]] });
  assert.equal(
    (await invoke("relay_route", { request: unlinkArgs })).kind,
    "rejected",
  );
  assert.equal(readFileSync(ghCalls, "utf8"), "work\n");
  assert.equal(readFileSync(apiCalls, "utf8"), "user\n");
  console.log(
    "PASS native scoped bind consent, stale rejection, one GitHub fixture verification, offline readback and unlink",
  );

  const accountRemoval = (request) =>
    invoke("relay_account_removal", { request });
  const referenced = await accountRemoval({
    kind: "preview",
    alias: "personal",
  });
  assert.equal(referenced.data.referenceCount, 1);
  assert.equal(referenced.data.confirmationId, null);
  const previewRemoval = async () => {
    const preview = await accountRemoval({ kind: "preview", alias: "work" });
    assert.equal(preview.data.referenceCount, 0);
    assert.equal(preview.data.unavailableCount, 0);
    assert.ok(preview.data.confirmationId);
    return {
      kind: "confirm",
      alias: "work",
      confirmationId: preview.data.confirmationId,
    };
  };
  const discardRemoval = await previewRemoval();
  assert.equal(
    (
      await accountRemoval({
        kind: "discard",
        confirmationId: discardRemoval.confirmationId,
      })
    ).data,
    true,
  );
  assert.equal((await accountRemoval(discardRemoval)).kind, "rejected");
  const confirmRemoval = await previewRemoval();
  assert.equal(
    (await accountRemoval({ ...confirmRemoval, alias: "personal" })).kind,
    "rejected",
  );
  assert.deepEqual(JSON.parse(readFileSync(fixtureRegistry, "utf8")), after);
  const removed = await accountRemoval(confirmRemoval);
  assert.equal(removed.kind, "removed");
  assert.deepEqual(
    removed.data.map((a) => a.alias),
    ["personal"],
  );
  assert.deepEqual(JSON.parse(readFileSync(fixtureRegistry, "utf8")), {
    ...after,
    accounts: { personal: after.accounts.personal },
  });
  assert.equal((await accountRemoval(confirmRemoval)).kind, "rejected");
  assert.equal(readFileSync(ghCalls, "utf8"), "work\n");
  assert.equal(readFileSync(apiCalls, "utf8"), "user\n");
  console.log(
    "PASS native reviewed offline account removal, bound account blocked, cancellation and one-use readback",
  );

  const accountSave = (request) => invoke("relay_account_save", { request });
  const beforeSave = JSON.parse(readFileSync(fixtureRegistry, "utf8"));
  const savedPreview = await accountSave({
    kind: "preview",
    mode: "add",
    alias: "work",
    login: "fixture-work",
  });
  assert.equal(savedPreview.data.before, null);
  assert.deepEqual(savedPreview.data.references, []);
  const saveApproval = {
    kind: "confirm",
    confirmationId: savedPreview.data.confirmationId,
    verifyOnline: true,
  };
  assert.equal(
    (await accountSave({ ...saveApproval, verifyOnline: false })).kind,
    "rejected",
  );
  assert.equal(readFileSync(apiCalls, "utf8"), "user\n");
  const saved = await accountSave(saveApproval);
  assert.equal(saved.kind, "saved");
  assert.equal(saved.data.account.subject, "202");
  assert.equal((await accountSave(saveApproval)).kind, "rejected");
  assert.equal(readFileSync(apiCalls, "utf8"), "user\nuser\n");
  const updatePreview = async (login) =>
    accountSave({ kind: "preview", mode: "update", alias: "personal", login });
  const wrongUpdate = await updatePreview("fixture-work");
  assert.equal(wrongUpdate.data.before.subject, "101");
  assert.equal(wrongUpdate.data.references[0].direction, "fetch");
  const savedState = JSON.parse(readFileSync(fixtureRegistry, "utf8"));
  assert.equal(
    (
      await accountSave({
        kind: "confirm",
        confirmationId: wrongUpdate.data.confirmationId,
        verifyOnline: true,
      })
    ).kind,
    "rejected",
  );
  assert.deepEqual(
    JSON.parse(readFileSync(fixtureRegistry, "utf8")),
    savedState,
  );
  const correctUpdate = await updatePreview("fixture-renamed");
  assert.deepEqual(correctUpdate.data.references, wrongUpdate.data.references);
  const updated = await accountSave({
    kind: "confirm",
    confirmationId: correctUpdate.data.confirmationId,
    verifyOnline: true,
  });
  assert.equal(updated.kind, "saved");
  assert.equal(updated.data.account.subject, "101");
  assert.equal(updated.data.account.login, "fixture-renamed");
  const finalDirectory = JSON.parse(readFileSync(fixtureRegistry, "utf8"));
  assert.deepEqual(finalDirectory.routes, beforeSave.routes);
  assert.deepEqual(finalDirectory.authors, beforeSave.authors);
  assert.equal(readFileSync(ghCalls, "utf8"), "work\nwork\nwork\nrenamed\n");
  assert.equal(readFileSync(apiCalls, "utf8"), "user\nuser\nuser\nuser\n");
  console.log(
    "PASS native reviewed GitHub registration, one-use online consent and same-subject update without route changes",
  );

  const readRegistry = () => JSON.parse(readFileSync(fixtureRegistry, "utf8"));
  async function approveRoute(direction, account, migration) {
    const preview = await route({
      kind: "preview",
      ...routeTarget,
      direction,
      account,
      ...(migration ? { migration } : {}),
    });
    assert.ok(preview.data.confirmationId);
    return {
      kind: "confirm-bind",
      projectId: routeTarget.projectId,
      pairId,
      confirmationId: preview.data.confirmationId,
      verifyOnline: true,
    };
  }
  // Replace the seeded stale references with real VR bindings for both directions.
  for (const direction of ["fetch", "push"]) {
    assert.equal(
      (await route(await approveRoute(direction, "personal"))).kind,
      "bound",
    );
  }
  const startMigration = readRegistry();
  const expectedSource = (direction) => ({
    bindingId: startMigration.routes.find((r) => r.direction === direction).id,
    fromAlias: "personal",
    fromSubject: "101",
    toSubject: "202",
  });
  const withoutProbe = readFileSync(apiCalls, "utf8");
  const deniedPreview = await evaluate(
    "return window.__TAURI_INTERNALS__.invoke('relay_route', {request: arguments[0]}).then(value => ({ok: value.ok, code: value.error?.code}));",
    {
      kind: "preview",
      ...routeTarget,
      account: "work",
      migration: {
        ...expectedSource("push"),
        bindingId: expectedSource("fetch").bindingId,
      },
    },
  );
  assert.equal(deniedPreview.ok, false);
  assert.equal(deniedPreview.code, "CONFLICT");
  assert.equal(readFileSync(apiCalls, "utf8"), withoutProbe);
  const firstStep = await approveRoute(
    "fetch",
    "work",
    expectedSource("fetch"),
  );
  assert.equal((await route(firstStep)).kind, "bound");
  const secondStep = await approveRoute("push", "work", expectedSource("push"));
  assert.equal(readFileSync(apiCalls, "utf8"), `${withoutProbe}user\n`);
  // Simulate a drift between the second offline review and confirmation.
  execFileSync("git", [
    "-C",
    worktree,
    "remote",
    "set-url",
    "--push",
    "origin",
    "https://github.com/relay-fixture/drifted",
  ]);
  assert.equal((await route(secondStep)).kind, "rejected");
  const partiallyMigrated = readRegistry();
  assert.equal(
    partiallyMigrated.routes.find((r) => r.direction === "fetch").account,
    "work",
  );
  assert.deepEqual(
    partiallyMigrated.routes.find((r) => r.direction === "push"),
    startMigration.routes.find((r) => r.direction === "push"),
  );
  assert.deepEqual(partiallyMigrated.accounts, startMigration.accounts);
  assert.deepEqual(partiallyMigrated.authors, startMigration.authors);
  assert.equal(readFileSync(apiCalls, "utf8"), `${withoutProbe}user\n`);
  writeFileSync(gitConfigPath, configBefore);
  console.log(
    "PASS native migration source guard, first direction readback and second direction drift without another credential probe",
  );
} catch (error) {
  console.error(`Focused window: ${focusedTitle()}`);
  const startup = await evaluate(`
    return { tauri: Boolean(window.__TAURI_INTERNALS__), root: Boolean(document.querySelector('#root')?.children.length),
      assets: [...document.scripts].filter(s => s.type === 'module').map(s => s.getAttribute('src')) };
  `).catch(() => null);
  console.error("Webview startup state:", startup);
  throw error;
} finally {
  await closeApp();
}

if (historical) {
  await rehearsePilotRollback({
    root,
    home,
    binary,
    historical,
    async withApp(executable, test) {
      await openApp(executable);
      try {
        await waitFor(() => visible("VibeHub"), "rollback app startup");
        await test(invoke);
      } finally {
        await closeApp();
      }
    },
  });
}
