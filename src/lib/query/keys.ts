/** Central query-key factory. Pages do not create ad-hoc cache keys. */
export const queryKeys = {
  tools: {
    all: ["tools"] as const,
    list: () => [...queryKeys.tools.all, "list"] as const,
    history: (toolId?: string) =>
      [...queryKeys.tools.all, "history", toolId ?? "all"] as const,
  },
  tasks: {
    all: ["tasks"] as const,
    list: () => [...queryKeys.tasks.all, "list"] as const,
  },
  confirmations: {
    all: ["confirmations"] as const,
    detail: (id: string) =>
      [...queryKeys.confirmations.all, "detail", id] as const,
  },
  settings: {
    all: ["settings"] as const,
    detail: () => [...queryKeys.settings.all, "detail"] as const,
  },
  workspaces: {
    all: ["workspaces"] as const,
    list: () => [...queryKeys.workspaces.all, "list"] as const,
  },
  projects: {
    all: ["projects"] as const,
    list: (query: object) =>
      [...queryKeys.projects.all, "list", query] as const,
    detail: (id: string) => [...queryKeys.projects.all, "detail", id] as const,
  },
  relay: {
    all: ["relay-read"] as const,
    pairs: (projectId: string, path: string) =>
      [...queryKeys.relay.all, "pairs", projectId, path] as const,
    pair: (projectId: string, path: string, pairId: string) =>
      [...queryKeys.relay.all, "pair", projectId, path, pairId] as const,
    handoff: (projectId: string, pairId: string) =>
      [...queryKeys.relay.all, "handoff", projectId, pairId] as const,
    directory: () => [...queryKeys.relay.all, "directory"] as const,
    accounts: () => [...queryKeys.relay.all, "account"] as const,
    account: (alias: string) => [...queryKeys.relay.accounts(), alias] as const,
    coverage: () => [...queryKeys.relay.all, "coverage"] as const,
    tools: () => [...queryKeys.relay.all, "tools"] as const,
  },
  pairs: {
    all: ["pairs"] as const,
    list: () => [...queryKeys.pairs.all, "list"] as const,
  },
  syncProfiles: {
    all: ["syncProfiles"] as const,
    list: () => [...queryKeys.syncProfiles.all, "list"] as const,
  },
  extensions: {
    all: ["extensions"] as const,
    plugins: () => [...queryKeys.extensions.all, "plugins"] as const,
  },
  snapshots: {
    all: ["snapshots"] as const,
    list: (query: object) =>
      [...queryKeys.snapshots.all, "list", query] as const,
    detail: (projectId: string, snapshotId: string) =>
      [...queryKeys.snapshots.all, "detail", projectId, snapshotId] as const,
    hooks: (projectId: string) =>
      [...queryKeys.snapshots.all, "hooks", projectId] as const,
  },
} as const;
