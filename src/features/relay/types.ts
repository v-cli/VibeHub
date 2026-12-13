export type ProjectId =
  "Lumen" | "Orbit" | "Tern" | "Ember" | "Quartz" | "Harbor" | "Sprout";
export type AccountId =
  "personal" | "work" | "oss" | "docs" | "legacy" | "harbor";
export type Direction = "fetch" | "push";
export type Files = Record<string, string>;
export type Author = { label: string; name: string; email: string };
export type Remote = { repo: string; fetch?: AccountId; push?: AccountId };
export type Snapshot = {
  tag: string;
  state: "present" | "missing";
  note?: string;
  files?: Files;
};
export type Project = {
  id: ProjectId;
  domain: string;
  goal: Action;
  pair?: string;
  branch?: string;
  author?: Author;
  localAuthor?: Author;
  remotes: Record<string, Remote>;
  source: Files;
  index: Files;
  work: Files;
  rules: string[];
  snapshots: Snapshot[];
  grant?: string;
  offlineAnalyze: boolean;
  version?: string;
  pending?: Preview;
};
export type Action =
  | "handoff"
  | "exclude"
  | "archive"
  | "catalog"
  | "access"
  | "risk"
  | "identity";
export type Draft =
  | { kind: "handoff" | "catalog" | "access" | "identity" }
  | { kind: "exclude" | "risk"; value: string }
  | { kind: "archive"; tag: string; note: string }
  | { kind: "bind"; direction: Direction; account?: AccountId };
export type Change = { path: string; before?: string; after?: string };
export type Result = {
  outcome:
    "ready" | "checked" | "blocked" | "pending" | "done" | "stale" | "unknown";
  summary: string;
  facts: string[];
  changes?: Change[];
};
export type Preview = {
  project: ProjectId;
  remote: string;
  draft: Draft;
  result: Result;
  at: number;
  revision: number;
  previousAccount?: AccountId;
};
export type Entry = {
  id: number;
  project?: ProjectId;
  remote?: string;
  draft: Draft["kind"] | "scan";
  direction?: Direction;
  accounts: AccountId[];
  at: number;
  previewAt?: number;
  previewFacts?: string[];
  reviewedAt?: number;
  result: Result;
  steps: string[];
};
export type Session = {
  remote: string;
  draft?: Draft;
  result?: Result;
  prompt: string;
  reply?: string;
  suggestion?: Draft;
};
export type ToolStatus = "approved" | "candidate" | "missing" | "unchecked";
export type RelayState = {
  selected: ProjectId;
  projects: Record<ProjectId, Project>;
  sessions: Record<ProjectId, Session>;
  revision: number;
  preview?: Preview;
  entries: Entry[];
  scannedAt?: number;
  fault: "none" | "readback";
  unverified?: number;
};
