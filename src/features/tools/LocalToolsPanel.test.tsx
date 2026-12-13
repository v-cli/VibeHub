import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { LocalToolsPanel } from "./LocalToolsPanel";
import { ipc } from "../../lib/ipc";
import type { LocalToolInventory } from "../../lib/ipc/types";

vi.mock("../../lib/ipc", () => ({
  ipc: {
    proposals: { draft: vi.fn() },
    localTools: {
      list: vi.fn(),
      enable: vi.fn(),
      disable: vi.fn(),
      pickAndRun: vi.fn(),
    },
  },
}));

afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

it("renders manifest labels and invokes only an approved operation ID", async () => {
  const ok = <T,>(data: T) => ({
    ok: true as const,
    data,
    requestId: "test",
    warnings: [],
  });
  const tool = {
    descriptor: {
      id: "fixture",
      label: "Custom data tool",
      executable: "/usr/bin/fixture",
      versionArgs: ["--version"],
      acceptedVersions: ["fixture 1"],
      operations: [
        { id: "get-summary", label: "Generate summary", args: ["summary"] },
      ],
    },
    manifestDigest: "abc",
    enabled: false,
    version: null,
  };
  let data: LocalToolInventory = {
    directory: "/data/local-tools",
    supported: true,
    issues: [],
    tools: [tool],
  };
  vi.mocked(ipc.localTools.list).mockImplementation(async () => ok(data));
  vi.mocked(ipc.localTools.enable).mockImplementation(async () => {
    data = {
      ...data,
      tools: [{ ...tool, enabled: true, version: "fixture 1" }],
    };
    return ok(data);
  });
  vi.mocked(ipc.localTools.disable).mockImplementation(async () => {
    data = { ...data, tools: [tool] };
    return ok(data);
  });
  vi.mocked(ipc.localTools.pickAndRun).mockResolvedValue(
    ok({ value: ["test"] }),
  );
  render(
    <QueryClientProvider client={new QueryClient()}>
      <LocalToolsPanel />
    </QueryClientProvider>,
  );
  const enable = await screen.findByRole("button", {
    name: "Review and enable for this session",
  });
  expect(
    screen.queryByRole("button", { name: "Generate summary…" }),
  ).toBeNull();
  expect(ipc.localTools.enable).not.toHaveBeenCalled();
  fireEvent.click(enable);
  await screen.findByRole("button", { name: "Generate summary…" });
  vi.mocked(ipc.proposals.draft).mockResolvedValue(
    ok({
      kind: "local-operation",
      toolId: "fixture",
      operationId: "get-summary",
      manifestDigest: "abc",
      label: "Generate summary",
    }),
  );
  fireEvent.click(
    screen.getByRole("button", { name: "Open offline assistant" }),
  );
  fireEvent.change(screen.getByLabelText("What would you like to do?"), {
    target: { value: "Generate summary" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Suggest draft" }));
  fireEvent.click(
    await screen.findByRole("button", { name: "Show in manual tools" }),
  );
  expect(ipc.proposals.draft).toHaveBeenCalledWith(
    "local-tools",
    "Generate summary",
  );
  expect(ipc.localTools.pickAndRun).not.toHaveBeenCalled();
  const run = screen.getByRole("button", {
    name: "Generate summary… (suggested)",
  });
  expect(ipc.localTools.enable).toHaveBeenCalledWith("fixture", "abc");
  await vi.waitFor(() => expect(run).toBeEnabled());
  fireEvent.click(run);
  const output = await screen.findByLabelText("Local JSON result");
  expect(output).toHaveTextContent("test");
  expect(ipc.localTools.pickAndRun).toHaveBeenCalledExactlyOnceWith(
    "fixture",
    "get-summary",
    "abc",
  );
  // Refetch keeps controls disabled until the operation is finished.
  await vi.waitFor(() =>
    expect(
      screen.getByRole("button", { name: "Disable local tool" }),
    ).toBeEnabled(),
  );
  fireEvent.click(screen.getByRole("button", { name: "Disable local tool" }));
  await screen.findByRole("button", {
    name: "Review and enable for this session",
  });
  expect(
    screen.queryByRole("button", { name: "Generate summary…" }),
  ).toBeNull();
  expect(screen.queryByLabelText("Local JSON result")).toBeNull();
});
