import {
  cleanup,
  waitFor,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../../app/App";
import { ipc } from "../../lib/ipc";
import type { RelayReadout } from "../../lib/ipc/relay";
import type {
  HandoffDiff,
  HandoffPlan,
  HandoffPending,
} from "../../lib/ipc/handoff";
import type {
  IndexedProject,
  VrExcludePreview,
  VrWorkbenchPair,
} from "../../lib/ipc/types";
import type { ApiResult } from "../../types/contracts";
import { useUiStore } from "../../store/uiStore";

vi.mock("../../lib/ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/ipc")>()),
  isDesktop: true,
}));
const ok = <T,>(data: T): ApiResult<T> => ({
  ok: true,
  data,
  requestId: "fixture",
  warnings: [],
});
const fail = (code: string, message: string): ApiResult<never> => ({
  ok: false,
  error: { code, message, retryable: false },
  requestId: "fixture",
  warnings: [],
});
const project = (id: string, name: string): IndexedProject => ({
  id,
  name,
  path: `/fixture/${id}`,
  kind: "plain",
  labels: [],
  favorite: false,
  workspaceRootId: "workspace",
  status: "ready",
  manuallyConfigured: true,
  hidden: false,
  lastModifiedAt: null,
  lastIndexedAt: null,
});
const first = project("hub-first", "First");
const second = project("hub-second", "Second");
const pair = (id: string, root: string): VrWorkbenchPair => ({
  id,
  name: id,
  privateRoot: root,
  gitRoot: `/fixture/git/${id}`,
  profileId: "profile",
});
const click = (name: string) =>
  fireEvent.click(screen.getByRole("button", { name }));
const context = () =>
  within(screen.getByRole("region", { name: "Project context" }));
async function open(initial = "/relay?projectId=hub-first") {
  render(<App initialEntries={[initial]} />);
  await screen.findByText(/Desktop · Registered local data/);
}
beforeEach(() => {
  localStorage.clear();
  useUiStore.setState({
    locale: "en",
    theme: "system",
    sidebarCollapsed: false,
  });
  vi.spyOn(ipc.projects, "list").mockResolvedValue(
    ok({ items: [first, second], page: 1, pageSize: 25, total: 2 }),
  );
  vi.spyOn(ipc.projects, "get").mockImplementation(async (id) =>
    id === first.id
      ? ok(first)
      : id === second.id
        ? ok(second)
        : fail("NOT_FOUND", "Project unavailable"),
  );
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("opens the real desktop on the Relay homepage and keeps project selection there", async () => {
  await open("/");
  expect(
    screen.getByRole("heading", { level: 1, name: "Handoff desk" }),
  ).toBeVisible();
  expect(document.querySelector(".sidebar")).toBeNull();
  expect(
    screen.queryByRole("complementary", { name: "Configuration assistant" }),
  ).not.toBeInTheDocument();
  expect(
    screen.getByRole("heading", { name: "Select a registered project" }),
  ).toBeVisible();
  await context().findByRole("option", { name: /First/ });
  fireEvent.change(context().getByLabelText("Project"), {
    target: { value: first.id },
  });
  expect(await screen.findByRole("heading", { name: "First" })).toBeVisible();
  fireEvent.click(
    screen.getByRole("button", { name: "Open offline simulation" }),
  );
  expect(
    screen.getByRole("complementary", { name: "Configuration assistant" }),
  ).toBeVisible();
  fireEvent.click(
    screen.getByRole("button", { name: "Return to desktop Relay" }),
  );
  expect(await screen.findByRole("heading", { name: "First" })).toBeVisible();
});

it(
  "reviews offline account removal, blocks incomplete coverage, and records a device receipt",
  { timeout: 15000 },
  async () => {
    const unused = { alias: "unused", login: "saved-unused", subject: "123" };
    const bound = { alias: "bound", login: "saved-bound", subject: "456" };
    const accounts = [unused, bound];
    vi.spyOn(ipc.relay, "read").mockImplementation(async (req) => {
      if (req.kind === "accounts")
        return ok({ kind: "accounts", data: accounts });
      if (req.kind === "account")
        return ok({
          kind: "account",
          data: {
            account: accounts.find((a) => a.alias === req.alias)!,
            bindings: [],
          },
        });
      return fail("NOT_FOUND", "Unexpected fixture request");
    });
    let coverage = false;
    const removal = vi
      .spyOn(ipc.relay, "accountRemoval")
      .mockImplementation(async (req) => {
        if (req.kind === "preview")
          return ok({
            kind: "preview",
            data: {
              account: accounts.find((a) => a.alias === req.alias)!,
              referenceCount: req.alias === "bound" ? 1 : 0,
              unavailableCount: coverage ? 0 : 1,
              confirmationId:
                coverage && req.alias === "unused" ? "approval" : null,
            },
          });
        if (req.kind === "confirm")
          return ok({ kind: "removed", data: [bound] });
        return ok({ kind: "discarded", data: true });
      });
    await open();
    click("Accounts");
    click("Read service accounts");
    fireEvent.click(
      await screen.findByRole("button", { name: "unused · @saved-unused" }),
    );
    click("Read stored references");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Review local account removal",
      }),
    );
    expect(
      await screen.findByText(/Coverage incomplete: 1 unavailable Pairs/),
    ).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Confirm local account removal" }),
    ).not.toBeInTheDocument();
    coverage = true;
    click("Review local account removal");
    await screen.findByRole("button", {
      name: "Confirm local account removal",
    });
    click("bound · @saved-bound");
    await waitFor(() =>
      expect(removal).toHaveBeenCalledWith({
        kind: "discard",
        confirmationId: "approval",
      }),
    );
    click("unused · @saved-unused");
    click("Read stored references");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Review local account removal",
      }),
    );
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Confirm local account removal",
      }),
    );
    expect(
      await screen.findByText(/Local account removed and directory read back/),
    ).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "unused · @saved-unused" }),
    ).not.toBeInTheDocument();
    expect(removal).toHaveBeenCalledWith({
      kind: "confirm",
      alias: "unused",
      confirmationId: "approval",
    });
    click("Journal");
    expect(
      screen.queryByText(/Local service account removal/),
    ).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Scope"), {
      target: { value: "all" },
    });
    expect(
      await screen.findByText(
        /Local service account removal · Applied and verified/,
      ),
    ).toBeVisible();
  },
);

it(
  "requires fresh consent for registration and displays shared update references",
  { timeout: 15000 },
  async () => {
    const account = { alias: "team", login: "saved-team", subject: "123" };
    const references = [
      {
        pairId: "vr-one",
        pairName: "Example Pair",
        remote: "origin",
        direction: "push" as const,
      },
    ];
    let directory: (typeof account)[] = [];
    vi.spyOn(ipc.relay, "read").mockImplementation(async (req) => {
      if (req.kind === "accounts")
        return ok({ kind: "accounts", data: directory });
      if (req.kind === "account")
        return ok({ kind: "account", data: { account, bindings: references } });
      return fail("NOT_FOUND", "Unexpected fixture request");
    });
    const save = vi
      .spyOn(ipc.relay, "accountSave")
      .mockImplementation(async (req) => {
        if (req.kind === "preview")
          return ok({
            kind: "preview",
            data: {
              alias: req.alias,
              login: req.login,
              mode: req.mode,
              before: req.mode === "update" ? account : null,
              references: req.mode === "update" ? references : [],
              sourceMatches: req.mode === "update",
              confirmationId:
                req.mode === "add" ? "add-review" : "update-review",
            },
          });
        if (req.kind === "confirm" && req.confirmationId === "add-review") {
          directory = [account];
          return ok({
            kind: "saved",
            data: { account, directory, changed: true },
          });
        }
        if (req.kind === "confirm")
          return ok({
            kind: "rejected",
            data: "Selected credential belongs to a different GitHub account.",
          });
        return ok({ kind: "discarded", data: true });
      });
    await open();
    click("Accounts");
    click("Register existing GitHub login");
    fireEvent.change(screen.getByLabelText("Account alias"), {
      target: { value: account.alias },
    });
    const login = () => screen.getByLabelText("Saved GitHub login");
    fireEvent.change(login(), { target: { value: account.login } });
    const consent = () =>
      screen.findByRole("checkbox", { name: /Allow VibeRemote/ });
    const confirm = () =>
      screen.findByRole("button", { name: "Verify and save account" });
    click("Preview account change offline");
    expect(await confirm()).toBeDisabled();
    fireEvent.click(await consent());
    expect(await confirm()).toBeEnabled();
    expect(save.mock.calls.some(([req]) => req.kind === "confirm")).toBe(false);
    fireEvent.change(login(), { target: { value: "changed-draft" } });
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith({
        kind: "discard",
        confirmationId: "add-review",
      }),
    );
    fireEvent.change(login(), { target: { value: account.login } });
    click("Preview account change offline");
    expect(await consent()).not.toBeChecked();
    fireEvent.click(await consent());
    fireEvent.click(await confirm());
    expect(
      await screen.findByText(/subject verified and account registered/),
    ).toBeVisible();
    click("Read stored references");
    fireEvent.click(
      await screen.findByRole("button", { name: "Review login source update" }),
    );
    fireEvent.change(login(), { target: { value: "different-login" } });
    click("Preview account change offline");
    expect(
      await screen.findByText(/only the same subject is allowed/),
    ).toBeVisible();
    expect(screen.getByText(/1 recorded direction references/)).toBeVisible();
    expect(await confirm()).toBeDisabled();
    fireEvent.click(await consent());
    fireEvent.click(await confirm());
    expect(
      await screen.findByText(
        /Selected credential belongs to a different GitHub account/,
      ),
    ).toBeVisible();
    expect(
      screen.getByRole("button", { name: "team · @saved-team" }),
    ).toBeVisible();
  },
);

it.each(["bound", "unknown", "rejected"] as const)(
  "handles a %s second migration result and records all three steps",
  { timeout: 15000 },
  async (outcome) => {
    const personal = {
      alias: "personal",
      login: "sample-personal",
      subject: "101",
    };
    const work = { alias: "work", login: "sample-work", subject: "202" };
    const endpoint = {
      host: "github.com",
      owner: "fixture",
      repository: "demo",
    };
    const bound = (bindingId: string) => ({
      status: "bound" as const,
      transport: "https",
      account: personal,
      endpoint,
      bindingId,
    });
    const origin = {
      remote: "origin",
      fetch: bound("origin-fetch"),
      push: bound("origin-push"),
    };
    const upstream = {
      remote: "upstream",
      fetch: bound("upstream-fetch"),
      push: {
        status: "unbound" as const,
        transport: "https",
        account: null,
        endpoint,
      },
    };
    const identity = {
      pairId: "vr-migration",
      author: {
        repositoryLocal: { name: null, email: null },
        binding: null,
        differsFromRepositoryLocal: null,
      },
      gh: { state: "unavailable" as const },
      orphanedBindings: [],
      remotes: [origin, upstream],
    };
    vi.spyOn(ipc.relay, "read").mockImplementation(async (req) => {
      if (req.kind === "pairs")
        return ok({
          kind: "pairs",
          data: {
            pairs: [pair(identity.pairId, first.path)],
            unavailableRoots: 0,
          },
        });
      if (req.kind === "accounts")
        return ok({ kind: "accounts", data: [personal, work] });
      if (req.kind === "pair")
        return ok({
          kind: "pair",
          data: {
            identity: ok(identity),
            worktree: ok({ branch: "main", clean: true, changed: 0 }),
          },
        });
      return fail("NOT_FOUND", "Unexpected fixture request");
    });
    const changedOrigin = {
      ...origin,
      fetch: { ...origin.fetch, bindingId: "new-fetch", account: work },
    };
    const route = vi
      .spyOn(ipc.relay, "route")
      .mockImplementation(async (req) => {
        if (req.kind === "preview")
          return ok({
            kind: "preview",
            data: {
              before: {
                ...identity,
                remotes: [
                  req.remote === "upstream"
                    ? upstream
                    : req.direction === "fetch"
                      ? origin
                      : changedOrigin,
                ],
              },
              proposed: work,
              changed: true,
              requiresOnlineVerification: true,
              confirmationId: `${req.remote}-${req.direction}-migration`,
              unavailableReason: null,
            },
          });
        if (
          req.kind === "confirm-bind" &&
          req.confirmationId === "origin-fetch-migration"
        )
          return ok({
            kind: "bound",
            data: { ...identity, remotes: [changedOrigin] },
          });
        if (req.kind === "confirm-bind" && outcome === "bound") {
          const changed =
            req.confirmationId === "origin-push-migration"
              ? {
                  ...changedOrigin,
                  push: {
                    ...origin.push,
                    bindingId: "new-push",
                    account: work,
                  },
                }
              : {
                  ...upstream,
                  fetch: {
                    ...upstream.fetch,
                    bindingId: "new-upstream-fetch",
                    account: work,
                  },
                };
          return ok({
            kind: "bound",
            data: { ...identity, remotes: [changed] },
          });
        }
        if (req.kind === "confirm-bind")
          return outcome === "unknown"
            ? ok({ kind: "unknown" })
            : ok({ kind: "rejected", data: "Reviewed target changed." });
        return ok({ kind: "discarded", data: true });
      });
    await open();
    fireEvent.click(
      await screen.findByRole("button", { name: "Check Pair registry" }),
    );
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Inspect worktree and identity",
      }),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Plan direction migration" }),
    );
    const source = await screen.findByLabelText("Source account");
    await within(source).findByRole("option", {
      name: "personal · @sample-personal",
    });
    fireEvent.change(source, { target: { value: "personal" } });
    fireEvent.change(screen.getByLabelText("Destination account"), {
      target: { value: "work" },
    });
    for (const target of [
      /^origin \/ Fetch/,
      /^origin \/ Push/,
      /^upstream \/ Fetch/,
    ]) {
      const checkbox = screen.getByRole("checkbox", { name: target });
      expect(checkbox).not.toBeChecked();
      fireEvent.click(checkbox);
    }
    click("Review selected migration scope");
    expect(route).not.toHaveBeenCalled();
    const confirm = () =>
      screen.findByRole("button", {
        name: "Verify and migrate this direction",
      });
    const consent = () =>
      screen.findByRole("checkbox", {
        name: /Allow GitHub.com subject verification/,
      });
    click("Preview migration direction offline");
    expect(await confirm()).toBeDisabled();
    fireEvent.click(await consent());
    fireEvent.click(await confirm());
    await screen.findByText(/Step 2 of 3/);
    expect(route).toHaveBeenCalledTimes(2);
    expect(route).toHaveBeenNthCalledWith(
      1,
      expect.objectContaining({
        kind: "preview",
        remote: "origin",
        direction: "fetch",
        account: "work",
        migration: {
          bindingId: "origin-fetch",
          fromAlias: "personal",
          fromSubject: "101",
          toSubject: "202",
        },
      }),
    );
    click("Preview migration direction offline");
    expect(await consent()).not.toBeChecked();
    expect(await confirm()).toBeDisabled();
    fireEvent.click(await consent());
    fireEvent.click(await confirm());
    if (outcome === "bound") {
      await screen.findByText(/Step 3 of 3/);
      expect(route).toHaveBeenCalledTimes(4);
      click("Preview migration direction offline");
      expect(await consent()).not.toBeChecked();
      fireEvent.click(await consent());
      fireEvent.click(await confirm());
      expect(
        await screen.findByText(
          /Directional account migration · Applied and verified/,
        ),
      ).toBeVisible();
      expect(route).toHaveBeenCalledTimes(6);
    } else {
      expect(
        await screen.findByText(
          outcome === "unknown"
            ? /Migration stopped: verify/
            : "Reviewed target changed.",
        ),
      ).toBeVisible();
      expect(route).toHaveBeenCalledTimes(4);
    }
    expect(
      screen.queryByRole("button", {
        name: "Preview migration direction offline",
      }),
    ).not.toBeInTheDocument();
    click("Journal");
    const receipt = await screen.findByRole("list", {
      name: "Migration step results",
    });
    expect(
      within(receipt).getByText(/origin \/ Fetch .* Completed/),
    ).toBeVisible();
    expect(
      within(receipt).getByText(
        outcome === "unknown"
          ? /origin \/ Push .* Needs verification/
          : outcome === "rejected"
            ? /origin \/ Push .* Not applied/
            : /origin \/ Push .* Completed/,
      ),
    ).toBeVisible();
    expect(
      within(receipt).getByText(
        outcome === "bound"
          ? /upstream \/ Fetch .* Completed/
          : /upstream \/ Fetch .* Not executed/,
      ),
    ).toBeVisible();
  },
);

describe("Relay desktop route", { timeout: 15000 }, () => {
  it("gates one Push rebind, requires separate consent, and discards approval on a Remote switch", async () => {
    const identity = {
      pairId: "vr-route",
      author: {
        repositoryLocal: { name: "Repo author", email: null },
        binding: null,
        differsFromRepositoryLocal: null,
      },
      gh: { state: "unavailable" as const },
      orphanedBindings: [],
      remotes: [
        {
          remote: "origin",
          fetch: {
            status: "bound" as const,
            transport: "https",
            account: { alias: "personal", login: "sample-personal" },
          },
          push: {
            status: "bound" as const,
            transport: "https",
            account: { alias: "personal", login: "sample-personal" },
          },
        },
        {
          remote: "upstream",
          fetch: {
            status: "bound" as const,
            transport: "https",
            account: { alias: "personal", login: "sample-personal" },
          },
          push: {
            status: "unbound" as const,
            transport: "https",
            account: null,
          },
        },
      ],
    };
    const work = { alias: "work", login: "sample-work", subject: "202" };
    let bindAvailable = false;
    let readbackUnknown = false;
    vi.spyOn(ipc.relay, "read").mockImplementation(async (req) => {
      if (req.kind === "pairs")
        return ok({
          kind: "pairs",
          data: {
            pairs: [pair(identity.pairId, first.path)],
            unavailableRoots: 0,
          },
        });
      if (req.kind === "accounts")
        return ok({ kind: "accounts", data: [work] });
      if (req.kind === "pair")
        return ok({
          kind: "pair",
          data: {
            identity: ok(identity),
            worktree: ok({ branch: "main", clean: true, changed: 0 }),
          },
        });
      return fail("NOT_FOUND", "Undefined fixture request");
    });
    const route = vi
      .spyOn(ipc.relay, "route")
      .mockImplementation(async (req) => {
        if (req.kind === "preview")
          return ok({
            kind: "preview",
            data: {
              before: {
                ...identity,
                remotes: identity.remotes.filter(
                  (remote) => remote.remote === req.remote,
                ),
              },
              proposed: req.account ? work : null,
              changed: true,
              requiresOnlineVerification: !!req.account,
              confirmationId: req.account
                ? bindAvailable
                  ? "bind-only"
                  : null
                : "one-direction-only",
              unavailableReason:
                req.account && !bindAvailable
                  ? "A healthy approved native GitHub CLI is required."
                  : null,
            },
          });
        if (req.kind === "confirm-bind" && readbackUnknown)
          return ok({ kind: "unknown" });
        if (req.kind === "confirm-bind")
          return ok({
            kind: "bound",
            data: {
              ...identity,
              remotes: [
                {
                  ...identity.remotes[0],
                  push: { ...identity.remotes[0].push, account: work },
                },
              ],
            },
          });
        if (req.kind === "confirm-unbind")
          return ok({
            kind: "unbound",
            data: {
              ...identity,
              remotes: [
                {
                  ...identity.remotes[0],
                  push: {
                    status: "unbound",
                    transport: "https",
                    account: null,
                  },
                },
              ],
            },
          });
        return ok({ kind: "discarded", data: true });
      });
    await open();
    await screen.findByRole("heading", { name: "First" });
    click("Check Pair registry");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Inspect worktree and identity",
      }),
    );
    const selector = await screen.findByLabelText("Remote", {
      selector: "select",
    });
    function selectOrigin() {
      fireEvent.change(selector, { target: { value: "origin" } });
      click("Review direction change");
      fireEvent.change(screen.getByLabelText("Direction"), {
        target: { value: "push" },
      });
    }
    selectOrigin();
    async function previewBind() {
      fireEvent.change(screen.getByLabelText("Route action"), {
        target: { value: "bind" },
      });
      fireEvent.change(await screen.findByLabelText("Proposed account"), {
        target: { value: "work" },
      });
      click("Preview selected direction");
    }
    await previewBind();
    expect(
      await screen.findByText(
        /Preview only. A healthy approved native GitHub CLI is required./,
      ),
    ).toBeVisible();
    expect(
      screen.queryByRole("checkbox", { name: /Allow VibeRemote/ }),
    ).not.toBeInTheDocument();
    expect(screen.getByText(/subject 202/)).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Confirm local unlink" }),
    ).not.toBeInTheDocument();
    expect(route).toHaveBeenCalledExactlyOnceWith({
      kind: "preview",
      projectId: first.id,
      pairId: identity.pairId,
      remote: "origin",
      direction: "push",
      account: "work",
    });
    bindAvailable = true;
    click("Preview selected direction");
    const checkbox = () =>
      screen.findByRole("checkbox", { name: /Allow VibeRemote/ });
    const confirmBind = () =>
      screen.findByRole("button", { name: "Verify account and bind" });
    expect(await confirmBind()).toBeDisabled();
    fireEvent.click(await checkbox());
    expect(await confirmBind()).toBeEnabled();
    expect(
      route.mock.calls.some(([request]) => request.kind === "confirm-bind"),
    ).toBe(false);
    fireEvent.change(selector, { target: { value: "upstream" } });
    await waitFor(() =>
      expect(route).toHaveBeenCalledWith({
        kind: "discard",
        confirmationId: "bind-only",
      }),
    );
    selectOrigin();
    await previewBind();
    expect(await checkbox()).not.toBeChecked();
    expect(await confirmBind()).toBeDisabled();
    fireEvent.click(await checkbox());
    fireEvent.click(await confirmBind());
    expect(await screen.findByText("Split identities")).toBeVisible();
    expect(
      screen.getByText(
        "Route bound and read back. No repository or push permissions verified.",
      ),
    ).toBeVisible();
    expect(route).toHaveBeenCalledWith({
      kind: "confirm-bind",
      projectId: first.id,
      pairId: identity.pairId,
      confirmationId: "bind-only",
      verifyOnline: true,
    });
    fireEvent.change(screen.getByLabelText("Route action"), {
      target: { value: "unbind" },
    });
    click("Preview selected direction");
    await screen.findByRole("button", { name: "Confirm local unlink" });
    fireEvent.change(selector, { target: { value: "upstream" } });
    await waitFor(() =>
      expect(route).toHaveBeenCalledWith({
        kind: "discard",
        confirmationId: "one-direction-only",
      }),
    );
    expect(
      screen.getByText("Push is unbound; Fetch is not a fallback."),
    ).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Confirm local unlink" }),
    ).not.toBeInTheDocument();
    selectOrigin();
    fireEvent.change(screen.getByLabelText("Route action"), {
      target: { value: "unbind" },
    });
    click("Preview selected direction");
    fireEvent.click(
      await screen.findByRole("button", { name: "Confirm local unlink" }),
    );
    expect(
      await screen.findByText(
        "Local route unlinked. No repository permissions were checked.",
      ),
    ).toBeVisible();
    readbackUnknown = true;
    await previewBind();
    fireEvent.click(await checkbox());
    fireEvent.click(await confirmBind());
    expect(await screen.findByText(/Route outcome is unknown/)).toBeVisible();
    click("Preview selected direction");
    expect(await confirmBind()).toBeDisabled();
    expect(await checkbox()).toBeDisabled();
    click("Journal");
    expect(screen.getByText(/Unlink origin \/ Push only/)).toBeVisible();
    expect(
      screen.getAllByText(/Bind origin \/ Push only; separately consented/),
    ).toHaveLength(2);
  });

  it("copies session templates by value into an explicitly reviewed VR author change", async () => {
    const bound = { name: "Mira Example", email: "author@example.invalid" };
    const repositoryLocal = {
      name: "Local Person",
      email: "local@example.invalid",
    };
    vi.spyOn(ipc.relay, "read").mockResolvedValue(
      ok({
        kind: "pairs",
        data: { pairs: [pair("vr-one", first.path)], unavailableRoots: 0 },
      }),
    );
    const author = vi
      .spyOn(ipc.relay, "author")
      .mockImplementation(async (input) => {
        if (input.kind === "prepare")
          return ok({
            kind: "prepared",
            data: {
              before: { repositoryLocal, bound: null },
              after: bound,
              confirmationId: "author-review",
            },
          });
        if (input.kind === "confirm")
          return ok({ kind: "applied", data: { repositoryLocal, bound } });
        if (input.kind === "inspect")
          return ok({ kind: "state", data: { repositoryLocal, bound } });
        return ok({ kind: "discarded", data: true });
      });
    await open();
    click("Accounts");
    click("Git authors");
    click("Add author template");
    fireEvent.change(screen.getByLabelText("Template label"), {
      target: { value: "Work fixture" },
    });
    fireEvent.change(screen.getByLabelText("Author name"), {
      target: { value: bound.name },
    });
    fireEvent.change(screen.getByLabelText("Author email"), {
      target: { value: bound.email },
    });
    click("Save author template");
    expect(author).not.toHaveBeenCalled();
    click("Back to Desk");
    await screen.findByRole("heading", { name: "First" });
    click("Check Pair registry");
    fireEvent.click(
      await screen.findByRole("button", { name: "Open Pair author" }),
    );
    const template = screen.getByLabelText(
      "Copy author template",
    ) as HTMLSelectElement;
    fireEvent.change(template, {
      target: { value: template.options[1].value },
    });
    expect(screen.getByLabelText("Proposed author email")).toHaveValue(
      bound.email,
    );
    expect(author).not.toHaveBeenCalled();
    click("Review author binding");
    const confirm = await screen.findByRole("button", {
      name: "Confirm Pair author change",
    });
    expect(screen.getByText(/Local Person/)).toBeVisible();
    expect(author).toHaveBeenCalledExactlyOnceWith({
      kind: "prepare",
      projectId: first.id,
      pairId: "vr-one",
      change: { kind: "bind", ...bound },
    });
    fireEvent.click(confirm);
    expect(
      await screen.findByText("Pair author change read back in VibeRemote."),
    ).toBeVisible();
    click("Manage author templates");
    click("Edit Work fixture");
    fireEvent.change(screen.getByLabelText("Author email"), {
      target: { value: "other@example.invalid" },
    });
    click("Save author template");
    click("Remove Work fixture");
    click("Remove template only");
    expect(author).toHaveBeenCalledTimes(2);
    click("Journal");
    expect(
      screen.getByText("Pair author change · Applied and verified"),
    ).toBeVisible();
    expect(
      screen.queryByText(/author@example.invalid/),
    ).not.toBeInTheDocument();
  });

  it("uses separate copy and Final diff approvals, and records only a single completion receipt", async () => {
    const match = pair("vr-one", first.path);
    vi.spyOn(ipc.relay, "read").mockResolvedValue(
      ok({ kind: "pairs", data: { pairs: [match], unavailableRoots: 0 } }),
    );
    const pending: HandoffPending = {
      planId: "plan-fixture",
      phase: "read-back",
      copied: 2,
    };
    const plan: HandoffPlan = {
      planId: pending.planId,
      privateRoot: match.privateRoot,
      gitRoot: match.gitRoot,
      branch: "main",
      operations: [
        {
          path: "src/theme.ts",
          before: { size: 1, mode: 420 },
          after: { size: 2, mode: 420 },
        },
        { path: "docs/usage.md", before: null, after: { size: 2, mode: 420 } },
      ],
      conflicts: [],
      deferred: [],
    };
    const final: HandoffDiff = {
      planId: plan.planId,
      reviewId: "final-review",
      copied: 2,
      branch: "main",
      unstaged: ["src/theme.ts"],
      untracked: ["docs/usage.md"],
      patch: "diff --git a/src/theme.ts b/src/theme.ts\n+mock diff line",
      stagedOnly: 0,
      hiddenChanges: 0,
      unavailable: null,
    };
    let reads = 0;
    const call = vi
      .spyOn(ipc.relay, "handoff")
      .mockImplementation(async (input) => {
        if (input.kind === "state") return ok({ kind: "state", data: null });
        if (input.kind === "prepare")
          return ok({
            kind: "prepared",
            data: {
              preview: plan,
              confirmationId: "copy-review",
              pending: null,
            },
          });
        if (input.kind === "confirm")
          return ok({ kind: "pending", data: pending });
        if (input.kind === "read-final")
          return ok({
            kind: "final",
            data:
              ++reads === 1
                ? {
                    ...final,
                    reviewId: null,
                    unavailable: "Could not read a complete diff",
                    patch: null,
                  }
                : final,
          });
        if (input.kind === "record-final")
          return ok({
            kind: "recorded",
            data: { planId: plan.planId, copied: 2, unstaged: 1, untracked: 1 },
          });
        return ok({ kind: "discarded", data: true });
      });
    await open();
    await screen.findByRole("heading", { name: "First" });
    click("Check Pair registry");
    fireEvent.click(
      await screen.findByRole("button", { name: "Open handoff" }),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Prepare Private → Git plan" }),
    );
    await screen.findByText("src/theme.ts");
    expect(call.mock.calls.some(([input]) => input.kind === "confirm")).toBe(
      false,
    );
    click("Confirm Private → Git copy");
    expect(
      await screen.findByRole("heading", { name: "Final diff pending" }),
    ).toBeVisible();
    expect(
      screen.queryByText(/Private → Git handoff · Final diff reviewed/),
    ).not.toBeInTheDocument();
    click("Read Final diff");
    expect(
      await screen.findByText(/Could not read a complete diff/),
    ).toBeVisible();
    expect(
      screen.getByRole("button", { name: "Record Final diff review" }),
    ).toBeDisabled();
    click("Read Final diff");
    expect(await screen.findByLabelText("Unstaged patch")).toBeVisible();
    fireEvent.click(
      screen.getByRole("checkbox", {
        name: /reviewed the listed untracked files separately/,
      }),
    );
    click("Record Final diff review");
    expect(
      await screen.findByText(
        "Final diff recorded. No Git publication performed.",
      ),
    ).toBeVisible();
    expect(call).toHaveBeenCalledWith({
      kind: "record-final",
      projectId: first.id,
      pairId: match.id,
      reviewId: "final-review",
      untrackedReviewed: true,
    });
    click("Journal");
    expect(
      screen.getAllByText("Private → Git handoff · Final diff reviewed"),
    ).toHaveLength(1);
    expect(screen.queryByText(/mock diff line/)).not.toBeInTheDocument();
  });
  it("requires an explicit Pair with multiple matches, and reports partial Git reads independently", async () => {
    const read = vi
      .spyOn(ipc.relay, "read")
      .mockImplementation(async (request) => {
        if (request.kind === "pairs")
          return ok({
            kind: "pairs",
            data: {
              pairs: [pair("vr-one", first.path), pair("vr-two", first.path)],
              unavailableRoots: 1,
            },
          });
        if (request.kind === "pair")
          return ok({
            kind: "pair",
            data: {
              worktree: fail(
                "PROTOCOL_MISMATCH",
                "Missing offline worktree status",
              ),
              identity: ok({
                pairId: request.pairId,
                author: {
                  repositoryLocal: { name: "Sample author", email: null },
                  binding: null,
                  differsFromRepositoryLocal: null,
                },
                gh: { state: "unavailable" },
                remotes: [
                  {
                    remote: "origin",
                    fetch: {
                      status: "bound",
                      transport: "https",
                      account: { alias: "reader", login: "test-reader" },
                    },
                    push: {
                      status: "unbound",
                      transport: "https",
                      account: null,
                    },
                  },
                ],
                orphanedBindings: [],
              }),
            },
          });
        return fail("NOT_FOUND", "Fixture unavailable");
      });
    await open();
    expect(await screen.findByRole("heading", { name: "First" })).toBeVisible();
    expect(read).not.toHaveBeenCalled();
    click("Check Pair registry");
    expect(await screen.findByText(/Partial registry coverage/)).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Inspect worktree and identity" }),
    ).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Pair"), {
      target: { value: "vr-two" },
    });
    click("Inspect worktree and identity");
    expect(
      await screen.findByText(/Missing offline worktree status/),
    ).toBeVisible();
    expect(
      screen.getByText("Push is unbound; Fetch is not a fallback."),
    ).toBeVisible();
    expect(
      screen.getByText(
        /This inspection did not check online authentication or repository permissions/,
      ),
    ).toBeVisible();
    expect(read.mock.calls.map(([request]) => request)).toEqual([
      { kind: "pairs", projectId: "hub-first" },
      { kind: "pair", projectId: "hub-first", pairId: "vr-two" },
    ]);
    expect(
      screen.queryByRole("button", {
        name: /confirm simulated|configure identity/i,
      }),
    ).not.toBeInTheDocument();
  });
  it("never shows a late Pair response under another project, and permits unpaired diagnostics", async () => {
    let finish: (reply: ApiResult<RelayReadout>) => void = () => {};
    vi.spyOn(ipc.relay, "read").mockImplementation((request) => {
      if (request.kind === "pairs" && request.projectId === first.id)
        return new Promise((resolve) => {
          finish = resolve;
        });
      return Promise.resolve(
        ok({ kind: "pairs", data: { pairs: [], unavailableRoots: 0 } }),
      );
    });
    const diagnose = vi
      .spyOn(ipc.snapshots, "diagnose")
      .mockResolvedValue(ok({ state: "index_missing" }));
    const acf = vi
      .spyOn(ipc.acf, "status")
      .mockResolvedValue(ok({ declared: false, mount: null }));
    await open();
    await screen.findByRole("heading", { name: "First" });
    click("Check Pair registry");
    fireEvent.change(context().getByLabelText("Project"), {
      target: { value: second.id },
    });
    await screen.findByRole("heading", { name: "Second" });
    finish(
      ok({
        kind: "pairs",
        data: { pairs: [pair("vr-other", first.path)], unavailableRoots: 0 },
      }),
    );
    click("Check Pair registry");
    expect(await screen.findByText(/Not paired in VR/)).toBeVisible();
    expect(screen.queryByText("vr-other")).not.toBeInTheDocument();
    click("Inspect saved versions");
    expect(await screen.findByText(/Archive index missing/)).toBeVisible();
    expect(diagnose).toHaveBeenCalledWith(second.id);
    click("Check source access");
    click("Inspect ACF access");
    expect(
      await screen.findByText(/No ACF mount for this project/),
    ).toBeVisible();
    expect(acf).toHaveBeenCalledWith(second.id);
  });
  it("reads tools without launching them, preserves the inventory on cancel, and switches to an isolated mock", async () => {
    const read = vi.spyOn(ipc.relay, "read").mockResolvedValue(
      ok({
        kind: "tools",
        data: {
          checkedAt: "2026-12-12T12:00:00Z",
          rows: [
            {
              id: "vr",
              name: "VibeRemote",
              candidates: [
                {
                  source: "path",
                  executablePath: "/fixture/bin/vr",
                  trusted: false,
                },
              ],
              cached: null,
            },
          ],
        },
      }),
    );
    const refresh = vi.spyOn(ipc.tools, "refresh");
    await open("/relay");
    click("Agents & Tools");
    click("Review discovery scope");
    click("Read tool inventory");
    expect(
      await screen.findByText(/VibeRemote · Untrusted candidate/),
    ).toBeVisible();
    click("Review discovery scope");
    click("Cancel inventory check");
    expect(screen.getByText(/VibeRemote · Untrusted candidate/)).toBeVisible();
    expect(read).toHaveBeenCalledTimes(1);
    expect(refresh).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    expect(screen.getByLabelText("Find registered projects")).toHaveFocus();
    click("Open offline simulation");
    expect(
      screen.getByText(/Offline simulation · Sample data only/),
    ).toBeVisible();
    expect(read).toHaveBeenCalledTimes(1);
  });
  it("prepares a Pair-only review, discards its approval when switching Pair, and records one verified receipt", async () => {
    const preview = (pairId: string): VrExcludePreview => ({
      pairId,
      profile: {
        id: "default",
        name: "Default",
        version: 1,
        rules: { include: [], exclude: [], preserve: [] },
      },
      proposedRules: { include: [], exclude: ["scratch/"], preserve: [] },
      referencedBy: [
        { id: pairId, name: pairId },
        { id: "vr-shared", name: "Other registered Pair" },
      ],
      changed: true,
    });
    vi.spyOn(ipc.relay, "read").mockImplementation(async (request) => {
      if (request.kind === "pairs")
        return ok({
          kind: "pairs",
          data: {
            pairs: [pair("vr-one", first.path), pair("vr-two", first.path)],
            unavailableRoots: 0,
          },
        });
      if (request.kind === "exclude-preview")
        return ok({ kind: "exclude-preview", data: preview(request.pairId) });
      return fail("NOT_FOUND", "Fixture unavailable");
    });
    const prepare = vi
      .spyOn(ipc.workbench, "prepareRelayExclude")
      .mockImplementation(async (input) =>
        ok({
          preview: preview(input.pairId),
          confirmationId: `confirm-${input.pairId}`,
        }),
      );
    const legacy = vi.spyOn(ipc.workbench, "prepareVrExclude");
    const discard = vi
      .spyOn(ipc.workbench, "discardVrExclude")
      .mockResolvedValue(ok(true));
    const apply = vi.spyOn(ipc.workbench, "applyVrExclude").mockResolvedValue(
      ok({
        id: "profile-new",
        name: "private-rules",
        version: 1,
        rules: { include: [], exclude: ["scratch/"], preserve: [] },
      }),
    );
    await open();
    await screen.findByRole("heading", { name: "First" });
    click("Check Pair registry");
    const pairSelector = await screen.findByLabelText("Pair");
    async function reviewPair(id: string) {
      fireEvent.change(pairSelector, { target: { value: id } });
      click("Exclude a private directory");
      fireEvent.change(screen.getByLabelText("Exclude glob"), {
        target: { value: "scratch/" },
      });
      click("Preview exclude rule");
      expect(await screen.findByText("Other registered Pair")).toBeVisible();
      expect(screen.queryByLabelText("Apply to")).not.toBeInTheDocument();
      fireEvent.change(screen.getByLabelText("New profile name"), {
        target: { value: "private-rules" },
      });
      click("Review selected scope");
      await screen.findByRole("button", {
        name: "Confirm and apply exclusion",
      });
    }
    await reviewPair("vr-one");
    expect(apply).not.toHaveBeenCalled();
    fireEvent.change(pairSelector, { target: { value: "" } });
    await waitFor(() => expect(discard).toHaveBeenCalledWith("confirm-vr-one"));
    expect(
      screen.queryByRole("button", { name: "Confirm and apply exclusion" }),
    ).not.toBeInTheDocument();
    await reviewPair("vr-two");
    expect(prepare).toHaveBeenLastCalledWith({
      projectId: first.id,
      pairId: "vr-two",
      exclude: "scratch/",
      profileName: "private-rules",
    });
    click("Confirm and apply exclusion");
    expect(
      await screen.findByText(
        /Exclude a private directory · Applied and verified/,
      ),
    ).toBeVisible();
    expect(apply).toHaveBeenCalledExactlyOnceWith("confirm-vr-two");
    expect(legacy).not.toHaveBeenCalled();
    click("Journal");
    expect(
      screen.getByText(/Exclude a private directory · Applied and verified/),
    ).toBeVisible();
    expect(screen.getByText(/First \/ vr-two · Confirmed/)).toBeVisible();
  });

  it.each(["Partially applied", "Result unknown"])(
    "discards a late VV review and keeps a %s receipt under the selected project",
    async (status) => {
      const read = vi.spyOn(ipc.snapshots, "reviewSave");
      const discard = vi
        .spyOn(ipc.snapshots, "discardSave")
        .mockResolvedValue(ok(true));
      const apply = vi.spyOn(ipc.snapshots, "applySave");
      if (status === "Partially applied") {
        apply.mockResolvedValue(
          ok({
            state: "partial",
            archivePath: "/fixture/archives/tag.zip",
            stage: "VERSION",
            indexUpdated: true,
          }),
        );
      } else {
        apply.mockRejectedValue(
          new Error("Synthetic interrupted IPC readback"),
        );
      }
      const makeReview = (projectPath: string, id: string) => ({
        confirmationId: id,
        message: "notes for review",
        reviewedFiles: [{ path: "README.md", bytes: 12, executable: false }],
        preview: {
          project: projectPath,
          archiveDirectory: "/fixture/archives",
          tag: "tag",
          indexState: "checked" as const,
          fileCount: 1,
          totalUncompressedBytes: 12,
          files: [],
          omittedFiles: 0,
          versionUpdate: {
            path: "VERSION" as const,
            kind: "create" as const,
            includedInZip: false,
            after: "archive_and_index" as const,
          },
          archiveCreated: false as const,
          hooksRun: false as const,
          cloudCopied: false as const,
          applySupported: false as const,
        },
      });
      let late: (data: ReturnType<typeof makeReview>) => void = () => {};
      read.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            late = (data) => resolve(ok(data));
          }),
      );
      read.mockResolvedValueOnce(ok(makeReview(second.path, "confirm-vv-two")));
      await open();
      await screen.findByRole("heading", { name: "First" });
      function prepare() {
        click("Save a local version");
        fireEvent.change(screen.getByLabelText("Version tag"), {
          target: { value: "tag" },
        });
        fireEvent.change(screen.getByLabelText("Save message"), {
          target: { value: "notes for review" },
        });
        click("Review local save");
      }
      prepare();
      fireEvent.change(context().getByLabelText("Project"), {
        target: { value: second.id },
      });
      await screen.findByRole("heading", { name: "Second" });
      late(makeReview(first.path, "confirm-vv-late"));
      await waitFor(() =>
        expect(discard).toHaveBeenCalledWith("confirm-vv-late"),
      );
      expect(apply).not.toHaveBeenCalled();
      prepare();
      expect(await screen.findByText("Full reviewed file list")).toBeVisible();
      click("Confirm and save local ZIP");
      expect(
        await screen.findByText(new RegExp(`Save a local version · ${status}`)),
      ).toBeVisible();
      expect(apply).toHaveBeenCalledExactlyOnceWith("confirm-vv-two");
      expect(
        screen.getByRole("button", { name: "Review local save" }),
      ).toBeDisabled();
      click("Journal");
      expect(screen.getByText(/Second · Confirmed/)).toBeVisible();
      expect(screen.queryByText("notes for review")).not.toBeInTheDocument();
    },
  );

  it("shows unavailable account coverage, retains directional references, and handles missing VC support", async () => {
    const analyze = vi
      .spyOn(ipc.extensions, "analyzeCommand")
      .mockResolvedValue(
        fail(
          "PROTOCOL_MISMATCH",
          "Installed VC lacks offline analyze support.",
        ),
      );
    const account = { alias: "work", login: "sample-work", subject: "43" };
    vi.spyOn(ipc.relay, "read").mockImplementation(async (request) => {
      if (request.kind === "accounts")
        return ok({ kind: "accounts", data: [account] });
      if (request.kind === "account")
        return ok({
          kind: "account",
          data: {
            account,
            bindings: [
              {
                pairId: "vr-one",
                pairName: "example",
                remote: "origin",
                direction: "fetch",
              },
            ],
          },
        });
      if (request.kind === "identity-coverage")
        return ok({
          kind: "identity-coverage",
          data: {
            inspectedPairs: 1,
            unavailablePairs: ["offline-pair"],
            orphanedBindings: 0,
          },
        });
      return fail("NOT_FOUND", "Fixture unavailable");
    });
    await open();
    click("Accounts");
    click("Read service accounts");
    fireEvent.click(
      await screen.findByRole("button", { name: "work · @sample-work" }),
    );
    click("Read stored references");
    expect(await screen.findByText("example / origin · Fetch")).toBeVisible();
    click("Inspect route coverage offline");
    expect(
      await screen.findByText(
        /Partial coverage. Unavailable Pairs: offline-pair/,
      ),
    ).toBeVisible();
    click("Back to Desk");
    await screen.findByRole("heading", { name: "First" });
    click("Open command assessment");
    fireEvent.change(screen.getByLabelText("Command text"), {
      target: { value: "git status" },
    });
    click("Assess offline");
    expect(
      await screen.findByText(/Installed VC lacks offline analyze support/),
    ).toBeVisible();
    expect(analyze).toHaveBeenCalledExactlyOnceWith("git status");
  });
});
