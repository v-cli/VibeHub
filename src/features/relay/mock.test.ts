import { describe, expect, it } from "vitest";
import {
  accounts,
  authors,
  finalDiff,
  identitySummary,
  initialState,
  inspect,
  projectIds,
  reduceRelay,
  uses,
  type Event,
} from "./mock";
import type { Draft, RelayState } from "./types";
const now = 1_000_000;
const draft = (value: Draft): Event => ({ type: "draft", draft: value });
const preview = (state: RelayState, value: Draft) =>
  [draft(value), { type: "inspect", now } as const].reduce(reduceRelay, state);
const confirm = (state: RelayState, time = now + 1) =>
  reduceRelay(state, { type: "confirm", now: time });

describe("Relay in-memory boundary and review", () => {
  it("runs exclusion, Private → Git, then a separate final review", () => {
    const initial = initialState();
    const p = initial.projects.Lumen;
    const excluded = confirm(
      preview(initial, { kind: "exclude", value: "scratch/" }),
    );
    expect(excluded.projects.Lumen.rules).toEqual(["scratch/"]);
    expect(excluded.projects.Lumen.source).toEqual(p.source);
    expect(excluded.projects.Lumen.work).toEqual(p.work);
    const reviewed = preview(excluded, { kind: "handoff" });
    expect(reviewed.preview?.result.changes?.map((c) => c.path)).toEqual([
      "src/theme.ts",
      "docs/usage.md",
    ]);
    const copied = confirm(reviewed);
    expect(copied.projects.Lumen.index).toEqual(p.index);
    expect(finalDiff(copied.projects.Lumen)).toEqual([
      {
        path: "src/theme.ts",
        before: p.index["src/theme.ts"],
        after: p.source["src/theme.ts"],
      },
      {
        path: "docs/usage.md",
        before: undefined,
        after: p.source["docs/usage.md"],
      },
    ]);
    expect(copied.entries[0].result.outcome).toBe("pending");
    expect(confirm(copied)).toBe(copied);
    const finished = reduceRelay(copied, { type: "final", now: now + 2 });
    expect(finished.projects.Lumen.pending).toBeUndefined();
    expect(finished.entries).toHaveLength(2);
    expect(finished.entries[0].result.outcome).toBe("done");
    expect(finished.entries[0].result.changes).toBeUndefined();
  });
  it("blocks the entire handoff when one file has a conflict or is a deletion candidate", () => {
    const initial = reduceRelay(initialState(), {
      type: "select",
      project: "Orbit",
    });
    initial.projects.Orbit.source["valid.md"] = "would copy";
    const blocked = preview(initial, { kind: "handoff" });
    expect(blocked.entries[0].result.facts).toContain(
      "Conflict: routes/metro.json",
    );
    expect(blocked.preview).toBeUndefined();
    expect(confirm(blocked)).toBe(blocked);
    expect(blocked.projects.Orbit.work).toEqual({
      "routes/metro.json": '{"interval": 12}',
    });
    const deletion = structuredClone(initial.projects.Orbit);
    delete deletion.source["routes/metro.json"];
    expect(inspect(deletion, "origin", { kind: "handoff" }).facts).toContain(
      "Deletion candidate: routes/metro.json",
    );
  });
  it("avoids copying when target already matches and still asks for final review", () => {
    const initial = initialState();
    initial.projects.Lumen.work = { ...initial.projects.Lumen.source };
    const checked = preview(initial, { kind: "handoff" });
    expect(checked.preview).toBeUndefined();
    expect(checked.projects.Lumen.pending).toBeDefined();
    expect(checked.entries[0].result.outcome).toBe("pending");
    expect(
      reduceRelay(checked, { type: "final", now }).entries[0].result.outcome,
    ).toBe("done");
  });
  it("reconciles the fixture directory after a single-direction binding", () => {
    const initial = initialState();
    const tally = (s: RelayState, id: "personal" | "work") => [
      new Set(uses(s, id).map((r) => r.project)).size,
      uses(s, id).length,
    ];
    expect(projectIds).toHaveLength(7);
    expect(Object.values(initial.projects).filter((p) => p.pair)).toHaveLength(
      6,
    );
    expect(
      Object.values(initial.projects).flatMap((p) => Object.keys(p.remotes)),
    ).toHaveLength(7);
    expect(Object.keys(accounts)).toHaveLength(6);
    expect(Object.keys(authors)).toHaveLength(5);
    expect(tally(initial, "personal")).toEqual([1, 2]);
    expect(tally(initial, "work")).toEqual([2, 3]);
    const state = confirm(
      preview(initial, { kind: "bind", direction: "push", account: "work" }),
    );
    expect(tally(state, "personal")).toEqual([1, 1]);
    expect(tally(state, "work")).toEqual([3, 4]);
    expect(
      Object.keys(accounts).flatMap((id) =>
        uses(state, id as keyof typeof accounts),
      ),
    ).toHaveLength(12);
    expect(state.projects.Lumen.author).toEqual(initial.projects.Lumen.author);
    expect(state.projects.Lumen.remotes.origin).toEqual({
      ...initial.projects.Lumen.remotes.origin,
      push: "work",
    });
    expect(identitySummary(state.projects.Lumen, "origin")).toBe(
      "Split identities",
    );
    expect(state.projects.Orbit).toEqual(initial.projects.Orbit);
    expect(state.entries[0]).toMatchObject({
      project: "Lumen",
      direction: "push",
      accounts: ["personal", "work"],
      result: { summary: "Binding updated; push permission not verified." },
    });
  });
  it("preserves fixtures and scope across read-only checks", () => {
    const { projects: p } = initialState();
    expect(inspect(p.Harbor, "origin", { kind: "identity" }).outcome).toBe(
      "blocked",
    );
    expect(
      inspect(p.Harbor, "origin", { kind: "bind", direction: "push" }).outcome,
    ).toBe("blocked");
    expect(inspect(p.Ember, "upstream", { kind: "identity" }).summary).toMatch(
      /Push unbound/,
    );
    expect(inspect(p.Ember, "origin", { kind: "catalog" }).facts).toEqual([
      "fw-2.1: ZIP missing",
      "fw-2.0: ZIP present, integrity not checked",
    ]);
    expect(inspect(p.Tern, "origin", { kind: "access" }).facts).toEqual([
      "handbook/review.md — explicit file grant",
      "Path and reason only; no file content read.",
    ]);
    expect(
      inspect(p.Quartz, "origin", { kind: "risk", value: "git status" })
        .summary,
    ).toMatch(/unavailable/);
    expect(inspect(p.Quartz, "origin", { kind: "identity" }).facts).toContain(
      "Local account record: Recheck required",
    );
    expect(
      inspect(p.Lumen, "origin", { kind: "risk", value: "git status" }).outcome,
    ).toBe("checked");
  });
  it("saves Sprout independently after review, without persisting notes in the journal", () => {
    const state = reduceRelay(initialState(), {
      type: "select",
      project: "Sprout",
    });
    expect(preview(state, { kind: "handoff" }).preview).toBeUndefined();
    const reviewed = preview(state, {
      kind: "archive",
      tag: "first-build",
      note: "personal draft text",
    });
    expect(reviewed.preview?.result.facts).toContain(
      "VERSION: Absent → first-build",
    );
    const saved = confirm(reviewed);
    expect(saved.projects.Sprout).toMatchObject({
      remotes: {},
      version: "first-build",
      work: {},
    });
    expect(saved.projects.Sprout.pair).toBeUndefined();
    expect(saved.projects.Sprout.snapshots[0].files).toEqual({
      "app/main.ts": "export const ready = true;",
      "README.md": "# Sprout",
      VERSION: "first-build",
    });
    expect(JSON.stringify(saved.entries)).not.toContain("personal draft text");
  });
  it("does not reuse approval after project/Remote switches, edits, timeout or dependency drift", () => {
    const state = preview(initialState(), {
      kind: "exclude",
      value: "scratch/",
    });
    const returned = (
      [
        { type: "select", project: "Orbit" },
        { type: "select", project: "Lumen" },
      ] satisfies Event[]
    ).reduce(reduceRelay, state);
    expect(returned.sessions.Lumen.draft).toEqual(state.sessions.Lumen.draft);
    expect(confirm(returned).projects.Lumen.rules).toEqual([]);
    expect(
      confirm(reduceRelay(state, draft({ kind: "exclude", value: "docs/" })))
        .projects.Lumen.rules,
    ).toEqual([]);
    expect(confirm(state, now + 300000).entries[0].result.outcome).toBe(
      "stale",
    );
    expect(
      confirm(reduceRelay(state, { type: "drift" })).entries[0].result.outcome,
    ).toBe("stale");
    const ember = preview(
      reduceRelay(initialState(), { type: "select", project: "Ember" }),
      { kind: "bind", direction: "push", account: "work" },
    );
    const switched = reduceRelay(ember, { type: "remote", remote: "upstream" });
    expect(
      confirm(switched).projects.Ember.remotes.upstream.push,
    ).toBeUndefined();
    expect(switched.sessions.Ember.draft).toBeUndefined();
  });
  it("halts on failed readback without repeating writes and keeps only one receipt", () => {
    const state = reduceRelay(initialState(), { type: "fault" });
    const failed = confirm(
      preview(state, { kind: "bind", direction: "push", account: "work" }),
    );
    expect(failed.entries[0].result.outcome).toBe("unknown");
    expect(
      preview(failed, { kind: "exclude", value: "scratch/" }).preview,
    ).toBeUndefined();
    expect(confirm(failed)).toBe(failed);
    const verified = reduceRelay(failed, { type: "verify", now: now + 2 });
    expect(verified.entries).toHaveLength(1);
    expect(verified.entries[0].result.facts).toContain(
      "Push: Work · @mira-work",
    );
    expect(verified.unverified).toBeUndefined();
    expect(reduceRelay(verified, { type: "reset" })).toEqual(initialState());
  });
  it("isolates assistant prompts and never treats a suggestion as a draft or approval", () => {
    const state = (
      [
        { type: "prompt", value: "exclude scratch/" },
        { type: "suggest" },
        { type: "select", project: "Orbit" },
      ] satisfies Event[]
    ).reduce(reduceRelay, initialState());
    expect(state.sessions.Lumen.suggestion).toEqual({
      kind: "exclude",
      value: "scratch/",
    });
    expect(state.sessions.Lumen.draft).toBeUndefined();
    expect(state.sessions.Orbit.prompt).toBe("");
    expect(state.entries).toEqual([]);
  });
});
