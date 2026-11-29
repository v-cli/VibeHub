// Dev-server-only fixture entry. Never imported by the production application.
import { createRoot } from "react-dom/client";
import { App } from "../../src/app/App";
import { mockIpc, resetMockIpc } from "../../src/lib/ipc/mock";
import { useUiStore } from "../../src/store/uiStore";
import type { ApiResult } from "../../src/types/contracts";
import "../../src/app/styles.css";
import "../../src/app/shared.css";
import "../../src/app/selects.css";
import "../../src/app/layout.css";
import "../../src/features/tools/tools.css";
import "../../src/features/git/git.css";
import "../../src/features/extensions/extensions.css";

async function start() {
  if ("__TAURI_INTERNALS__" in window) {
    throw new Error("Browser fixtures must not run inside Tauri");
  }
  const scenario =
    new URLSearchParams(location.search).get("scenario") ?? "normal";
  if (
    ![
      "empty",
      "normal",
      "missing-tools",
      "failure",
      "narrow",
      "collapsed",
    ].includes(scenario)
  ) {
    throw new Error(`Unknown baseline scenario: ${scenario}`);
  }
  localStorage.clear();
  sessionStorage.clear();
  resetMockIpc();
  useUiStore.setState({
    locale: "zh-CN",
    theme: "light",
    sidebarCollapsed: scenario === "collapsed",
  });
  const ok = <T,>(data: T): ApiResult<T> => ({
    ok: true,
    data,
    warnings: [],
    requestId: "ux-baseline",
  });
  let route = "/";
  if (scenario === "empty") {
    mockIpc.workspaces.list = async () => ok([]);
    mockIpc.projects.list = async () =>
      ok({ items: [], total: 0, page: 1, pageSize: 100 });
    mockIpc.pairs.list = async () => ok([]);
    mockIpc.tasks.list = async () => ok([]);
    mockIpc.tools.list = async () => ok([]);
  } else if (scenario === "failure") {
    mockIpc.projects.list = async () => ({
      ok: false,
      error: {
        code: "IO_ERROR",
        message: "Synthetic baseline failure",
        retryable: true,
      },
      warnings: [],
      requestId: "ux-baseline",
    });
  } else if (scenario === "missing-tools") {
    route = "/tools";
  } else {
    const projects = await mockIpc.projects.list({ page: 1, pageSize: 100 });
    const profiles = await mockIpc.syncProfiles.list();
    if (!projects.ok || !profiles.ok) throw new Error("Fixture lookup failed");
    const source = projects.data.items.find((project) => project.kind === "vv");
    const target = projects.data.items.find(
      (project) => project.kind === "git",
    );
    if (!source || !target || !profiles.data[0])
      throw new Error("Fixture context missing");
    const pair = await mockIpc.pairs.create({
      name: "Baseline project · one-way sync",
      privateProjectId: source.id,
      gitProjectId: target.id,
      sourceSubpath: null,
      syncDirection: "private_to_git",
      syncProfileId: profiles.data[0].id,
      defaultGitIdentityId: null,
      autoSnapshotBeforeSync: false,
    });
    if (!pair.ok) throw new Error("Fixture pair creation failed");
    sessionStorage.setItem("vibegui:selected-pair", pair.data.id);
    localStorage.setItem("vibegui:selected-pair", pair.data.id);
    route = "/sync";
  }
  document.getElementById("baseline-label")!.textContent += ` · ${scenario}`;
  createRoot(document.getElementById("root")!).render(
    <App initialEntries={[route]} />,
  );
}

void start().catch((error: unknown) => {
  document.getElementById("root")!.textContent = String(error);
});
