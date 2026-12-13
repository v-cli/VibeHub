import intents from "./intent-samples.json";
import type {
  AccountId,
  Action,
  Author,
  Change,
  Draft,
  Files,
  Preview,
  Project,
  ProjectId,
  RelayState,
  Result,
  ToolStatus,
} from "./types";

export const accounts = {
  personal: {
    label: "Personal",
    login: "mira-dev",
    status: "Verified in demo",
  },
  work: { label: "Work", login: "mira-work", status: "Verified in demo" },
  oss: { label: "Open Source", login: "oss-mira", status: "Registered" },
  docs: { label: "Docs Reader", login: "docs-reader", status: "Recorded" },
  harbor: {
    label: "Harbor Reader",
    login: "harbor-reader",
    status: "Recorded",
  },
  legacy: { label: "Legacy", login: "legacy-dev", status: "Recheck required" },
} satisfies Record<AccountId, { label: string; login: string; status: string }>;
export const authors = {
  personal: {
    label: "Personal",
    name: "Mira Chen",
    email: "mira@example.invalid",
  },
  work: {
    label: "Work",
    name: "Mira Chen",
    email: "mira@work.example.invalid",
  },
  docs: { label: "Docs", name: "Mira Docs", email: "docs@example.invalid" },
  lab: { label: "Lab", name: "Mira Lab", email: "lab@example.invalid" },
  release: {
    label: "Release",
    name: "Harbor Release Bot",
    email: "release@example.invalid",
  },
} satisfies Record<string, Author>;
export const actions: Record<Action | "bind" | "scan", string> = {
  handoff: "Prepare handoff",
  exclude: "Exclude a private directory",
  archive: "Save local version",
  catalog: "Inspect saved versions",
  access: "Check source access",
  risk: "Assess command risk",
  identity: "Check remote identity",
  bind: "Configure identity",
  scan: "Scan tool samples",
};
export const tools: {
  name: string;
  group: string;
  status: ToolStatus;
  capability: string;
}[] = [
  {
    name: "Claude Code",
    group: "Agent CLI",
    status: "unchecked",
    capability: "Integration information only",
  },
  {
    name: "Codex",
    group: "Agent CLI",
    status: "unchecked",
    capability: "Integration information only",
  },
  {
    name: "git",
    group: "Third-party CLI",
    status: "approved",
    capability: "Status and diff",
  },
  {
    name: "gh",
    group: "Third-party CLI",
    status: "candidate",
    capability: "PATH candidate; version not probed",
  },
  {
    name: "vr",
    group: "v-cli",
    status: "approved",
    capability: "Pair, rules, sync plan",
  },
  {
    name: "vv",
    group: "v-cli",
    status: "approved",
    capability: "Reviewed local save",
  },
  {
    name: "vc",
    group: "v-cli",
    status: "approved",
    capability: "Offline analyze depends on the project sample",
  },
  {
    name: "acf",
    group: "v-cli",
    status: "approved",
    capability: "Existing mount and grant diagnostics",
  },
  {
    name: "vs",
    group: "v-cli",
    status: "missing",
    capability: "Not discovered",
  },
];
const ids = [
  "Lumen",
  "Orbit",
  "Tern",
  "Ember",
  "Quartz",
  "Harbor",
  "Sprout",
] as const;
export const projectIds: readonly ProjectId[] = ids;
const authorText = (a?: Author) =>
  a ? `${a.name} <${a.email}>` : "Not configured";
export const accountText = (id?: AccountId) =>
  id ? `${accounts[id].label} · @${accounts[id].login}` : "Unbound";
export function identitySummary(project: Project, remoteName: string) {
  const remote = project.remotes[remoteName];
  if (!project.pair) return "Private only";
  if (!remote) return "No remote";
  if (remote.fetch && remote.push)
    return remote.fetch === remote.push
      ? `${accountText(remote.fetch)} · Both`
      : "Split identities";
  return remote.fetch
    ? "Fetch only · Push unbound"
    : remote.push
      ? "Push only · Fetch unbound"
      : "Fetch and Push unbound";
}

export function initialState(): RelayState {
  function fixture(
    id: ProjectId,
    domain: string,
    goal: Action,
    source: Files,
    index: Files,
    tag?: string,
    author?: Author,
    repo?: string,
    fetch?: AccountId,
    push?: AccountId,
  ): Project {
    return {
      id,
      domain,
      goal,
      source,
      index,
      work: { ...index },
      snapshots: tag ? [{ tag, state: "present" }] : [],
      rules: [],
      author: author && { ...author },
      localAuthor: author && { ...author },
      pair: repo ? id : undefined,
      branch: repo ? "main" : undefined,
      remotes: repo
        ? { origin: { repo: `github.com/${repo}`, fetch, push } }
        : {},
      offlineAnalyze: true,
    };
  }
  const projects = {
    Lumen: fixture(
      "Lumen",
      "Design system",
      "exclude",
      {
        "src/theme.ts": 'export const theme = "iris";',
        "docs/usage.md": "# Lumen usage",
        "scratch/notes.md": "Design review notes.",
        ".env": "# Private simulation",
      },
      { "src/theme.ts": 'export const theme = "slate";' },
      "design-v0",
      authors.personal,
      "mira-dev/lumen",
      "personal",
      "personal",
    ),
    Orbit: fixture(
      "Orbit",
      "Transit planner",
      "handoff",
      {
        "routes/metro.json": '{"interval": 8}',
        "tmp/notes.md": "Service notes",
      },
      { "routes/metro.json": '{"interval": 10}' },
      "route-v3",
      authors.work,
      "metro-lab/orbit",
      "work",
      "work",
    ),
    Tern: fixture(
      "Tern",
      "Documentation portal",
      "access",
      {
        "handbook/review.md": "Review checklist",
        "drafts/outline.md": "Unpublished outline",
      },
      { "handbook/review.md": "Previous checklist" },
      "handbook-v2",
      authors.docs,
      "metro-lab/tern",
      "docs",
      "work",
    ),
    Ember: fixture(
      "Ember",
      "Sensor firmware",
      "catalog",
      { "src/board.c": "int revision = 21;", "boards/pinmap.csv": "pin,role" },
      { "src/board.c": "int revision = 20;" },
      "fw-2.0",
      authors.lab,
      "oss-mira/ember",
      "oss",
      "oss",
    ),
    Quartz: fixture(
      "Quartz",
      "Reporting CLI",
      "risk",
      { "reports/schema.json": '{"format": 2}' },
      { "reports/schema.json": '{"format": 1}' },
      "report-v1",
      authors.personal,
      "legacy-dev/quartz",
      "legacy",
      "legacy",
    ),
    Harbor: fixture(
      "Harbor",
      "Deployment manifests",
      "identity",
      {
        "deploy/service.yml": "replicas: 3",
        "overrides/local.yml": "replicas: 1",
      },
      { "deploy/service.yml": "replicas: 2" },
      "deploy-v4",
      authors.release,
      "ops-demo/harbor",
      "harbor",
    ),
    Sprout: fixture(
      "Sprout",
      "New mobile app",
      "archive",
      { "app/main.ts": "export const ready = true;", "README.md": "# Sprout" },
      {},
    ),
  };
  projects.Orbit.work["routes/metro.json"] = '{"interval": 12}';
  projects.Orbit.rules = ["tmp/"];
  projects.Tern.rules = ["drafts/"];
  projects.Tern.grant = "handbook/review.md";
  projects.Ember.remotes.upstream = {
    repo: "github.com/ember-community/ember",
    fetch: "oss",
  };
  projects.Ember.snapshots.unshift({ tag: "fw-2.1", state: "missing" });
  projects.Quartz.offlineAnalyze = false;
  projects.Harbor.rules = ["overrides/"];
  return {
    selected: "Lumen",
    projects,
    sessions: Object.fromEntries(
      ids.map((id) => [
        id,
        { remote: projects[id].pair ? "origin" : "", prompt: "" },
      ]),
    ) as RelayState["sessions"],
    revision: 0,
    entries: [],
    fault: "none",
  };
}

export function uses(state: RelayState, id: AccountId) {
  return projectIds.flatMap((project) =>
    Object.entries(state.projects[project].remotes).flatMap(([remote, value]) =>
      (["fetch", "push"] as const)
        .filter((direction) => value[direction] === id)
        .map((direction) => ({ project, remote, direction })),
    ),
  );
}
export function defaultDraft(kind: Action, p: Project): Draft {
  if (kind === "archive")
    return { kind, tag: p.id === "Sprout" ? "first-build" : "", note: "" };
  if (kind === "exclude")
    return { kind, value: p.id === "Lumen" ? "scratch/" : "" };
  if (kind === "risk") return { kind, value: "git status" };
  return { kind };
}
const result = (
  outcome: Result["outcome"],
  summary: string,
  facts: string[] = [],
  changes?: Change[],
): Result => ({ outcome, summary, facts, changes });
const diff = (before: Files, after: Files): Change[] =>
  [...new Set([...Object.keys(before), ...Object.keys(after)])]
    .filter((path) => before[path] !== after[path])
    .map((path) => ({ path, before: before[path], after: after[path] }));
const protectedPath = (path: string) => path.split("/").includes(".env");

export function inspect(p: Project, remoteName: string, draft: Draft): Result {
  const remote = p.remotes[remoteName];
  switch (draft.kind) {
    case "handoff": {
      if (!p.pair)
        return result(
          "blocked",
          "No Pair; local versions are still available.",
        );
      if (p.pending)
        return result("blocked", "Finish the pending Final diff review first.");
      const ignored = (path: string) =>
        protectedPath(path) || p.rules.some((rule) => path.startsWith(rule));
      const paths = [
        ...new Set([
          ...Object.keys(p.source),
          ...Object.keys(p.index),
          ...Object.keys(p.work),
        ]),
      ].filter((path) => !ignored(path));
      const conflicts = paths.filter(
        (path) =>
          p.source[path] !== p.index[path] &&
          p.work[path] !== p.index[path] &&
          p.source[path] !== p.work[path],
      );
      const deletions = paths.filter(
        (path) => p.source[path] === undefined && p.index[path] !== undefined,
      );
      if (conflicts.length || deletions.length)
        return result("blocked", "Handoff blocked; no files overwritten.", [
          ...conflicts.map((path) => `Conflict: ${path}`),
          ...deletions.map((path) => `Deletion candidate: ${path}`),
        ]);
      const changes = paths
        .filter(
          (path) =>
            p.source[path] !== undefined &&
            p.source[path] !== p.index[path] &&
            p.source[path] !== p.work[path],
        )
        .map((path) => ({ path, before: p.work[path], after: p.source[path] }));
      return result(
        "ready",
        changes.length
          ? "Review Private → Git tree changes"
          : "No copy needed; proceed to Final diff.",
        [
          `Private/${p.id} → Git/${p.id}`,
          "Protected: .env",
          `Pair exclusions: ${p.rules.join(", ") || "None"}`,
          "No staging, commit, push or archive.",
        ],
        changes,
      );
    }
    case "exclude": {
      if (!p.pair)
        return result("blocked", "No Pair; no synchronization rules to edit.");
      const value = draft.value.trim();
      if (
        !/^(?:[\w.-]+\/)+$/.test(value) ||
        value.split("/").some((part) => part === "." || part === "..") ||
        !Object.keys(p.source).some((path) => path.startsWith(value))
      )
        return result(
          "blocked",
          "Enter an existing project-relative directory ending in /.",
        );
      if (p.rules.includes(value))
        return result("blocked", "That directory is already excluded.");
      return result("ready", "Add a Pair-only exclusion", [
        `${p.pair}: + ${value}`,
        "Future sync only; existing files and snapshot scope are unchanged.",
      ]);
    }
    case "archive": {
      const tag = draft.tag.trim();
      if (
        !/^[\w][\w.-]{0,63}$/.test(tag) ||
        p.snapshots.some((s) => s.tag === tag)
      )
        return result(
          "blocked",
          "Enter a new snapshot tag (letters, numbers, ., - or _).",
        );
      return result("ready", "Review local snapshot contents", [
        `ZIP: Snapshots/${p.id}/${tag}.zip`,
        `VERSION: ${p.version ?? "Absent"} → ${tag}`,
        `Note: ${draft.note || "None"}`,
        "Complete simulated manifest:",
        ...Object.keys(p.source).filter((path) => !protectedPath(path)),
        "VERSION (updated)",
      ]);
    }
    case "catalog":
      return result(
        "checked",
        "Snapshot index inspected",
        p.snapshots.length
          ? p.snapshots.map(
              (s) =>
                `${s.tag}: ${s.state === "missing" ? "ZIP missing" : "ZIP present, integrity not checked"}`,
            )
          : ["No indexed snapshots in this sample."],
      );
    case "access":
      return p.grant
        ? result("checked", "Existing ACF mount is active", [
            `${p.grant} — explicit file grant`,
            "Path and reason only; no file content read.",
          ])
        : result("blocked", "No active ACF mount; no paths inspected.");
    case "risk":
      if (!p.offlineAnalyze)
        return result("blocked", "VC offline analyze is unavailable.", [
          "Installed sample advertises doctor and explain; no fallback.",
        ]);
      if (!draft.value.trim())
        return result("blocked", "Enter a command to assess.");
      return result("checked", "Offline assessment (simulated)", [
        draft.value.trim() === "git status"
          ? "Known sample: read-only Git status."
          : "Unknown command: effects not verified.",
        "The input was not executed.",
      ]);
    case "identity":
      if (!remote) return result("blocked", "No remote selected.");
      return result(
        remote.push ? "checked" : "blocked",
        remote.push
          ? "Remote identity inspected offline"
          : "Push unbound; no account selected or push attempted.",
        [
          remote.repo,
          `Repository author: ${authorText(p.localAuthor)}`,
          `VR author: ${authorText(p.author)}`,
          `Fetch: ${accountText(remote.fetch)}`,
          `Push: ${accountText(remote.push)}`,
          `Local account record: ${remote.push ? accounts[remote.push].status : "Not configured for Push"}`,
          "Visibility and push permission not verified.",
        ],
      );
    case "bind":
      if (!remote) return result("blocked", "No remote selected.");
      if (!draft.account)
        return result("blocked", "Choose an account explicitly.");
      if (remote[draft.direction] === draft.account)
        return result(
          "blocked",
          "That direction is already bound to this account.",
        );
      if (accounts[draft.account].status === "Recheck required")
        return result("blocked", "Selected account needs re-verification.");
      return result("ready", "Review one direction only", [
        remote.repo,
        `Fetch: ${accountText(remote.fetch)}${draft.direction === "fetch" ? ` → ${accountText(draft.account)}` : " (unchanged)"}`,
        `Push: ${accountText(remote.push)}${draft.direction === "push" ? ` → ${accountText(draft.account)}` : " (unchanged)"}`,
        `VR author (unchanged): ${authorText(p.author)}`,
        `Repository author (unchanged): ${authorText(p.localAuthor)}`,
        "Repository, working tree, history and other projects stay unchanged.",
      ]);
  }
}

export type Event =
  | { type: "select"; project: ProjectId; remote?: string }
  | { type: "remote"; remote: string }
  | { type: "draft"; draft?: Draft }
  | { type: "prompt"; value: string }
  | { type: "suggest" }
  | { type: "inspect" | "confirm" | "final" | "scan" | "verify"; now: number }
  | { type: "cancel" | "reset" | "drift" | "fault" };

function log(
  state: RelayState,
  now: number,
  output: Result,
  steps: string[],
  review?: Preview,
  scan = false,
) {
  const session = state.sessions[state.selected];
  const draft = review?.draft ?? session.draft;
  if (!scan && !draft) return;
  const direction =
    draft?.kind === "bind" && !scan ? draft.direction : undefined;
  const remote =
    state.projects[state.selected].remotes[review?.remote ?? session.remote];
  const candidates = scan
    ? []
    : draft?.kind === "bind"
      ? [review?.previousAccount, draft.account]
      : draft?.kind === "identity"
        ? [remote?.fetch, remote?.push]
        : [];
  const safeFacts = (facts: string[]) =>
    draft?.kind === "archive"
      ? facts.filter((fact) => !fact.startsWith("Note:"))
      : facts;
  state.entries.unshift({
    id: (state.entries[0]?.id ?? 0) + 1,
    project: scan ? undefined : state.selected,
    remote: scan ? undefined : (review?.remote ?? session.remote),
    draft: scan ? "scan" : draft!.kind,
    direction,
    accounts: [...new Set(candidates.filter((id) => id !== undefined))],
    at: now,
    previewAt: review?.result.outcome === "ready" ? review.at : undefined,
    previewFacts:
      review?.result.outcome === "ready"
        ? [
            review.result.summary,
            ...safeFacts(review.result.facts),
            ...(review.result.changes ?? []).map((change) => change.path),
          ]
        : undefined,
    result: { ...output, changes: undefined, facts: safeFacts(output.facts) },
    steps,
  });
}

export function reduceRelay(current: RelayState, event: Event): RelayState {
  if (event.type === "reset") return initialState();
  const state = structuredClone(current);
  const p = state.projects[state.selected];
  const session = state.sessions[state.selected];
  const draft = session.draft;
  switch (event.type) {
    case "select":
      state.selected = event.project;
      if (
        event.remote &&
        state.projects[event.project].remotes[event.remote] &&
        state.sessions[event.project].remote !== event.remote
      ) {
        state.sessions[event.project].remote = event.remote;
        if (state.sessions[event.project].draft?.kind === "bind")
          state.sessions[event.project].draft = undefined;
        state.sessions[event.project].result = undefined;
      }
      if (session.result?.outcome === "ready") session.result = undefined;
      state.preview = undefined;
      break;
    case "remote":
      if (!p.remotes[event.remote] || event.remote === session.remote)
        return current;
      session.remote = event.remote;
      if (draft?.kind === "bind") session.draft = undefined;
      session.result = undefined;
      state.preview = undefined;
      break;
    case "draft":
      session.draft = event.draft;
      session.result = undefined;
      state.preview = undefined;
      break;
    case "cancel":
      if (!state.preview) return current;
      state.preview = undefined;
      if (session.result?.outcome === "ready") session.result = undefined;
      break;
    case "drift":
      state.revision++;
      break;
    case "fault":
      state.fault = state.fault === "none" ? "readback" : "none";
      break;
    case "prompt":
      session.prompt = event.value;
      session.reply = undefined;
      session.suggestion = undefined;
      break;
    case "suggest": {
      const q = session.prompt.toLowerCase();
      const kind = (Object.keys(intents) as (keyof typeof intents)[]).find(
        (action) => intents[action].some((word) => q.includes(word)),
      );
      const value = session.prompt.match(
        /(?:^|\s)((?:[\w.-]+\/)+)(?:\s|$)/,
      )?.[1];
      const tag = session.prompt.match(
        /(?:tag:\s*|snapshot\s+|archive\s+)([\w.-]+)/i,
      )?.[1];
      session.suggestion =
        kind === "exclude"
          ? value
            ? { kind, value }
            : undefined
          : kind === "archive"
            ? tag
              ? { kind, tag, note: "" }
              : undefined
            : kind === "risk"
              ? undefined
              : kind
                ? defaultDraft(kind, p)
                : undefined;
      session.reply =
        kind === "identity"
          ? "Inspect the selected Remote first. Which direction and account do you intend to change?"
          : session.suggestion
            ? "Review and edit this suggestion before checking scope."
            : kind === "exclude"
              ? "Which project-relative directory should be excluded? Include the trailing /."
              : kind === "archive"
                ? "Which tag should the local version use? Example: snapshot first-build."
                : kind === "risk"
                  ? "Which command should be assessed? Open the assessment draft and enter it without executing."
                  : "Choose a goal: handoff, exclusion, snapshot, catalog, source access, command risk or remote identity.";
      break;
    }
    case "inspect": {
      if (!draft) return current;
      if (
        state.unverified !== undefined &&
        !["catalog", "access", "risk", "identity"].includes(draft.kind)
      )
        return current;
      const output = inspect(p, session.remote, draft);
      session.result = output;
      const remote = p.remotes[session.remote];
      const review: Preview = {
        project: p.id,
        remote: session.remote,
        draft,
        result: output,
        at: event.now,
        revision: state.revision,
        previousAccount:
          draft.kind === "bind" ? remote?.[draft.direction] : undefined,
      };
      if (
        output.outcome === "ready" &&
        draft.kind === "handoff" &&
        !output.changes?.length
      ) {
        p.pending = review;
        session.draft = undefined;
        session.result = result(
          "pending",
          "No copy needed; Final diff still needs review.",
        );
        state.preview = undefined;
        log(
          state,
          event.now,
          session.result,
          ["Scope checked; no copy needed", "Working tree read back"],
          review,
        );
      } else if (output.outcome === "ready") state.preview = review;
      else {
        state.preview = undefined;
        log(
          state,
          event.now,
          output,
          ["Target / capability checked", "No write"],
          review,
        );
      }
      break;
    }
    case "confirm": {
      const r = state.preview;
      if (!draft || !r || state.unverified !== undefined) return current;
      state.preview = undefined;
      if (
        r.project !== p.id ||
        r.remote !== session.remote ||
        r.revision !== state.revision ||
        event.now < r.at ||
        event.now - r.at >= 300000 ||
        JSON.stringify(r.draft) !== JSON.stringify(draft) ||
        JSON.stringify(r.result) !==
          JSON.stringify(inspect(p, session.remote, draft))
      ) {
        session.result = result(
          "stale",
          "Preview expired or changed. Check scope again.",
        );
        log(
          state,
          event.now,
          session.result,
          ["Preview invalidated", "No write"],
          r,
        );
        break;
      }
      state.revision++;
      let output: Result;
      switch (draft.kind) {
        case "exclude":
          p.rules.push(draft.value.trim());
          output = result(
            "done",
            "Pair exclusion added and read back.",
            p.rules,
          );
          break;
        case "archive": {
          p.version = draft.tag.trim();
          const files = Object.fromEntries(
            Object.entries(p.source).filter(([path]) => !protectedPath(path)),
          );
          files.VERSION = p.version;
          p.snapshots.unshift({
            tag: p.version,
            note: draft.note,
            files,
            state: "present",
          });
          output = result(
            "done",
            "Index, ZIP presence and VERSION read back.",
            [
              `Snapshots/${p.id}/${p.version}.zip`,
              `VERSION: ${p.version}`,
              "ZIP integrity not checked.",
            ],
          );
          break;
        }
        case "bind": {
          if (!draft.account) return current;
          const remote = p.remotes[session.remote];
          remote[draft.direction] = draft.account;
          output = result(
            "done",
            "Binding updated; push permission not verified.",
            [
              remote.repo,
              `Fetch: ${accountText(remote.fetch)}`,
              `Push: ${accountText(remote.push)}`,
              r.result.facts[3],
              r.result.facts[4],
              r.result.facts[5],
            ],
          );
          break;
        }
        case "handoff":
          for (const change of r.result.changes ?? [])
            if (change.after !== undefined) p.work[change.path] = change.after;
          p.pending = r;
          output = result(
            "pending",
            "Working tree updated; Final diff still needs review.",
            [
              `Git/${p.id}`,
              ...(r.result.changes ?? []).map((change) => change.path),
            ],
          );
          break;
        default:
          return current;
      }
      session.draft = undefined;
      session.result = output;
      const steps = [
        "Scope previewed",
        "Human approval consumed",
        "Simulated write executed",
      ];
      if (state.fault === "readback") {
        state.fault = "none";
        output = result(
          "unknown",
          "Readback failed; verify independently before another write.",
          ["Execution requested; result not confirmed. No automatic retry."],
        );
        session.result = output;
        log(state, event.now, output, [...steps, "Readback unavailable"], r);
        state.unverified = state.entries[0].id;
      } else
        log(
          state,
          event.now,
          output,
          [...steps, "Read back from simulation"],
          r,
        );
      break;
    }
    case "verify": {
      const entry = state.entries.find((e) => e.id === state.unverified);
      if (!entry || entry.project !== p.id) return current;
      const remote = entry.remote ? p.remotes[entry.remote] : undefined;
      entry.result = result(
        entry.draft === "handoff" ? "pending" : "done",
        "Independent simulation readback completed.",
        entry.draft === "bind" && remote
          ? [
              `Fetch: ${accountText(remote.fetch)}`,
              `Push: ${accountText(remote.push)}`,
              "Push permission not verified.",
            ]
          : entry.draft === "archive"
            ? [
                `VERSION: ${p.version}`,
                `ZIP present: ${p.snapshots.find((s) => s.tag === p.version)?.state === "present" ? "Yes" : "No"}`,
              ]
            : entry.draft === "exclude"
              ? p.rules
              : ["Working tree read back; Final diff remains pending."],
      );
      entry.steps.push(
        `Readback verified at ${new Date(event.now).toISOString()}`,
      );
      session.result = entry.result;
      state.unverified = undefined;
      break;
    }
    case "final": {
      if (!p.pending || state.unverified !== undefined) return current;
      const review = p.pending;
      const entry = state.entries.find(
        (e) =>
          e.project === p.id &&
          e.draft === "handoff" &&
          e.previewAt === review.at &&
          e.result.outcome === "pending",
      );
      const output = result(
        "done",
        "Handoff reviewed; no Git publication performed.",
        finalDiff(p).map(
          (c) =>
            `${c.before === undefined ? "Untracked" : "Unstaged"}: ${c.path}`,
        ),
      );
      if (entry) {
        entry.result = output;
        entry.steps.push("Final diff reviewed by user");
        entry.reviewedAt = event.now;
      } else
        log(
          state,
          event.now,
          output,
          [
            "Scope checked; no copy needed",
            "Working tree read back",
            "Final diff reviewed by user",
          ],
          review,
        );
      p.pending = undefined;
      session.result = output;
      break;
    }
    case "scan":
      state.scannedAt = event.now;
      log(
        state,
        event.now,
        result("checked", "Mock tool inventory scanned.", [
          "Only in-memory samples; no programs started.",
        ]),
        ["Scope shown", "Sample inventory read"],
        undefined,
        true,
      );
      break;
  }
  return state;
}
export const finalDiff = (p: Project) => diff(p.index, p.work);
export const pendingResult = (state: RelayState) =>
  state.entries.find((e) => e.id === state.unverified);
