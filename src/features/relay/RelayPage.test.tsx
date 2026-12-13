import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../../app/App";
import { ipc } from "../../lib/ipc";
import { useUiStore } from "../../store/uiStore";

const button = (name: string) => screen.getByRole("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const recommendation = (name: string) =>
  fireEvent.click(
    within(document.querySelector(".relay-pass") as HTMLElement).getByRole(
      "button",
      { name },
    ),
  );
const review = () =>
  within(screen.getByRole("region", { name: "Draft and review" }));
const project = (value: string) =>
  fireEvent.change(screen.getByLabelText("Project"), { target: { value } });
const check = () => click("Check scope");
const confirm = () => click("Confirm simulated changes");
async function open() {
  render(<App initialEntries={["/relay"]} />);
  await screen.findByRole("heading", { level: 1, name: "Handoff desk" });
}
beforeEach(() => {
  localStorage.clear();
  useUiStore.setState({
    locale: "en",
    sidebarCollapsed: false,
    theme: "system",
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Relay entry and mock views", { timeout: 15000 }, () => {
  it("completes the two Lumen reviews and blocks Orbit without calling the project IPC", async () => {
    const list = vi.spyOn(ipc.projects, "list");
    const workspaces = vi.spyOn(ipc.workspaces, "list");
    await open();
    recommendation("Exclude a private directory");
    check();
    confirm();
    fireEvent.click(
      screen.getAllByRole("button", { name: "Prepare handoff" })[0],
    );
    check();
    expect(review().getByText("src/theme.ts")).toBeInTheDocument();
    expect(review().getByText("docs/usage.md")).toBeInTheDocument();
    expect(review().queryByText("scratch/notes.md")).not.toBeInTheDocument();
    expect(review().queryByText(".env")).not.toBeInTheDocument();
    confirm();
    expect(
      screen.getByRole("heading", { name: "Final diff · Lumen" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("Handoff reviewed; no Git publication performed."),
    ).not.toBeInTheDocument();
    click("Record Final diff review");
    expect(
      screen.getByText("Handoff reviewed; no Git publication performed."),
    ).toBeInTheDocument();
    project("Orbit");
    fireEvent.click(
      screen.getAllByRole("button", { name: "Prepare handoff" })[0],
    );
    check();
    expect(
      review().getByText("Conflict: routes/metro.json"),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Confirm simulated changes" }),
    ).not.toBeInTheDocument();
    expect(list).not.toHaveBeenCalled();
    expect(workspaces).not.toHaveBeenCalled();
  });
  it("updates only Push, links back from Accounts, and exposes the journal receipt", async () => {
    await open();
    click("Configure identity");
    fireEvent.change(review().getByLabelText("Account"), {
      target: { value: "work" },
    });
    check();
    expect(
      review().getByText("Fetch: Personal · @mira-dev (unchanged)"),
    ).toBeInTheDocument();
    expect(
      review().getByText("Push: Personal · @mira-dev → Work · @mira-work"),
    ).toBeInTheDocument();
    confirm();
    expect(button("Split identities")).toBeInTheDocument();
    expect(
      screen.getByText("Binding updated; push permission not verified."),
    ).toBeInTheDocument();
    click("Accounts");
    fireEvent.click(screen.getByRole("button", { name: /Work · @mira-work/ }));
    expect(
      screen.getAllByText("3 projects / 3 remotes / 4 directions"),
    ).toHaveLength(2);
    click("Lumen / Lumen / origin · Push");
    click("Journal");
    fireEvent.change(screen.getByLabelText("Direction"), {
      target: { value: "push" },
    });
    fireEvent.change(screen.getByLabelText("Account"), {
      target: { value: "personal" },
    });
    fireEvent.click(
      screen.getByText("Lumen / origin · Configure identity · Completed"),
    );
    expect(screen.getByText("Human approval consumed")).toBeVisible();
    click("Desk");
    project("Harbor");
    recommendation("Check remote identity");
    check();
    expect(
      review().getByText(
        "Push unbound; no account selected or push attempted.",
      ),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Confirm simulated changes" }),
    ).not.toBeInTheDocument();
  });
  it("requires a fresh scope check after the project changes", async () => {
    await open();
    recommendation("Exclude a private directory");
    check();
    project("Sprout");
    project("Lumen");
    expect(review().getByLabelText("Directory")).toHaveValue("scratch/");
    expect(
      screen.queryByRole("button", { name: "Confirm simulated changes" }),
    ).not.toBeInTheDocument();
    check();
    expect(button("Confirm simulated changes")).toBeEnabled();
  });
  it("retains the last complete inventory on cancellation and resets on refresh", async () => {
    await open();
    click("Agents & Tools");
    click("Review scan scope");
    click("Scan tool samples");
    const time = screen.getByText(/Last complete mock scan:/).textContent;
    click("Review scan scope");
    click("Cancel scan");
    expect(screen.getByText(time!)).toBeVisible();
    click("Journal");
    fireEvent.change(screen.getByLabelText("Scope"), {
      target: { value: "all" },
    });
    expect(
      screen.getByText("Device · Scan tool samples · Checked"),
    ).toBeVisible();
    cleanup();
    await open();
    click("Agents & Tools");
    expect(screen.getByText("Inventory not checked")).toBeVisible();
  });
});
