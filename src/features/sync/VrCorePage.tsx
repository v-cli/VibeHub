import { useEffect, useState } from "react";
import { Page } from "../../app/pages/DashboardPage";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel } from "../../lib/ipc/result";

import type { VrWorkbenchPair, VrWorkbenchProfile } from "../../lib/ipc/types";
import { VrExcludePreview } from "./VrExcludePreview";
import { LocalGitIdentityPanel } from "./LocalGitIdentityPanel";

async function listWorkbenchPairs() {
  const result = await ipc.workbench.read("vr.pair.list");
  if (!result.ok) throw new Error(apiErrorLabel(result.error));
  return result.data.pairs;
}
async function listWorkbenchProfiles() {
  const result = await ipc.workbench.listVrProfiles();
  if (!result.ok) throw new Error(apiErrorLabel(result.error));
  return result.data.profiles;
}
type CoreView = "pairs" | "sync" | "git";
type PlanSummary = {
  id: string;
  createdAt: string;
  pairId: string;
  pairName: string;
  action?: string;
  direction?: string;
};

/** VR owns pair IDs, policy, plans and baselines. Never use GUI SQLite IDs for these calls. */
export function VrCorePage({ view }: { view: CoreView }) {
  const [pairs, setPairs] = useState<VrWorkbenchPair[]>([]);
  const [profiles, setProfiles] = useState<VrWorkbenchProfile[]>([]);
  const [legacyCount, setLegacyCount] = useState<number | null>(null);
  const [selected, setSelected] = useState("");
  const [name, setName] = useState("");
  const [profileName, setProfileName] = useState("");
  const [profileId, setProfileId] = useState("");
  const [exclude, setExclude] = useState("");
  const [privateRoot, setPrivateRoot] = useState("");
  const [gitRoot, setGitRoot] = useState("");
  const [direction, setDirection] = useState("bidirectional");
  const [paths, setPaths] = useState("");
  const [message, setMessage] = useState("");
  const [authorName, setAuthorName] = useState("");
  const [authorEmail, setAuthorEmail] = useState("");
  const [remote, setRemote] = useState("");
  const [branch, setBranch] = useState("");
  const [identityRef, setIdentityRef] = useState("");
  const [externalAuth, setExternalAuth] = useState(false);
  const [owner, setOwner] = useState("");
  const [repository, setRepository] = useState("");
  const [setupReview, setSetupReview] = useState<{
    operation: "project.init" | "git.attach-github";
    id?: string;
    options: Record<string, string>;
    data: unknown;
  } | null>(null);
  const [recoveryReview, setRecoveryReview] = useState<{
    kind: "sync" | "git";
    id: string;
    data: unknown;
  } | null>(null);
  const [recoveryId, setRecoveryId] = useState("");
  const [identityReview, setIdentityReview] = useState<{
    pair: string;
    remote: string;
    reference: string;
    allowExternalAuth: boolean;
    data: unknown;
  } | null>(null);
  const [review, setReview] = useState<{
    id: string;
    kind: "sync" | "git";
    data: unknown;
  } | null>(null);
  const [savedPlans, setSavedPlans] = useState<PlanSummary[]>([]);
  const [output, setOutput] = useState<unknown>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function call(
    operation: string,
    id?: string,
    options?: Record<string, string | string[] | boolean>,
    dir?: string,
  ) {
    const result = await ipc.vibeRemote.core(operation, id, dir, options);
    if (!result.ok) throw new Error(apiErrorLabel(result.error));
    return result.data;
  }
  async function refreshPlans() {
    if (view === "pairs") return;
    const data = (await call(`${view}.plans`)) as { plans: PlanSummary[] };
    if (!Array.isArray(data.plans))
      throw new Error("VR returned an invalid plan list.");
    setSavedPlans(data.plans);
  }
  async function refresh() {
    const [pairData, profileData] = await Promise.all([
      listWorkbenchPairs(),
      view === "pairs" ? listWorkbenchProfiles() : Promise.resolve([]),
    ]);
    setPairs(pairData);
    setProfiles(profileData);
    await refreshPlans();
  }
  useEffect(() => {
    let active = true;
    void ipc.pairs
      .list()
      .then((result) => {
        if (active && result.ok) setLegacyCount(result.data.length);
      })
      .catch(() => {
        /* Legacy inventory is optional; never use it as VR state. */
      });
    Promise.all([
      listWorkbenchPairs(),
      view === "pairs" ? listWorkbenchProfiles() : Promise.resolve([]),
      view === "pairs" ? Promise.resolve(null) : call(`${view}.plans`),
    ])
      .then(([p, r, plans]) => {
        if (!active) return;
        setPairs(p);
        setProfiles(r);
        if (plans) {
          const rows = (plans as { plans?: PlanSummary[] }).plans;
          if (!Array.isArray(rows))
            throw new Error("VR returned an invalid plan list.");
          setSavedPlans(rows);
        }
      })
      .catch((e: Error) => {
        if (active) setError(e.message);
      });
    return () => {
      active = false;
    };
  }, [view]);
  async function perform(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  async function reviewPlan(kind: "sync" | "git", id: string) {
    const data = await call(`${kind}.show`, id);
    const actualId = (data as { plan?: { id?: string } }).plan?.id;
    if (!actualId || actualId !== id)
      throw new Error("VR returned a different saved plan; apply is blocked.");
    setReview({ id, kind, data });
    setOutput(data);
  }
  async function previewSetup(
    operation: "project.init" | "git.attach-github",
    id: string | undefined,
    options: Record<string, string>,
  ) {
    const data = await call(operation, id, options);
    setSetupReview({ operation, id, options, data });
    setOutput(data);
  }
  async function applySetup() {
    if (!setupReview) return;
    const { operation, id, options, data } = setupReview;
    const fresh = await call(operation, id, options);
    if (JSON.stringify(fresh) !== JSON.stringify(data)) {
      setSetupReview(null);
      setOutput(fresh);
      throw new Error("Setup preview changed. Review again before confirming.");
    }
    const warning =
      operation === "git.attach-github"
        ? "This only configures origin. VibeHub has NOT checked whether the GitHub repository exists or is private."
        : "This creates an empty Git worktree and a VR pair. It does not copy or publish files.";
    if (!window.confirm(`${warning}\nApprove ${operation}?`)) return;
    const result = await call(operation, id, { ...options, confirm: true });
    setSetupReview(null);
    setOutput(result);
    await refresh();
  }
  async function inspectRecovery(kind: "sync" | "git", id: string) {
    const data = await call(`${kind}.inspect`, id);
    setRecoveryReview({ kind, id, data });
    setOutput(data);
  }
  async function recover() {
    if (!recoveryReview || recoveryReview.kind !== view) return;
    const { kind, id, data } = recoveryReview;
    const fresh = await call(`${kind}.inspect`, id);
    if (JSON.stringify(fresh) !== JSON.stringify(data)) {
      setRecoveryReview(null);
      setOutput(fresh);
      throw new Error(
        "Recovery journal changed. Review it again before continuing.",
      );
    }
    const warning =
      kind === "sync"
        ? "Roll back only VR-recorded file writes. External edits will block recovery."
        : "Reconcile the recorded Git operation. Uncertain network pushes require manual remote verification; this will NOT acknowledge an uncertain result.";
    if (!window.confirm(`${warning}\nRecover operation ${id}?`)) return;
    const result = await call(
      `${kind}.recover`,
      id,
      kind === "sync" ? { confirm: true, rollback: true } : { confirm: true },
    );
    setRecoveryReview(null);
    setOutput(result);
    await refresh();
  }
  async function plan() {
    const data = await call("sync.plan", selected, undefined, direction);
    const id = (data as { plan?: { id?: string } }).plan?.id;
    if (!id)
      throw new Error(
        "VR did not return a saved plan ID. No apply is possible.",
      );
    await refreshPlans();
    await reviewPlan("sync", id);
  }
  async function apply() {
    if (!review || review.kind !== view) return;
    // Re-read the exact saved plan before the user confirms it; VR revalidates again at apply.
    const current = await call(`${review.kind}.show`, review.id);
    if (JSON.stringify(current) !== JSON.stringify(review.data)) {
      setReview(null);
      setOutput(current);
      throw new Error(
        "Saved plan changed since review. Inspect it again before applying.",
      );
    }
    if (
      !window.confirm(
        `Apply the reviewed ${review.kind} plan ${review.id}?\nReview the displayed changes first. This may write files or access Git.`,
      )
    )
      return;
    const result = await call(`${review.kind}.apply`, review.id, {
      confirm: true,
    });
    setOutput({ reviewed: current, result });
    setReview(null);
    await refresh();
  }
  return (
    <Page
      title={
        view === "pairs"
          ? "VibeRemote · Pairs"
          : view === "sync"
            ? "VibeRemote · Sync"
            : "VibeRemote · Git"
      }
      intro="Protocol 2 · CLI and GUI share VibeRemote state. Existing VibeHub pairs are legacy data and are not automatically migrated."
    >
      {error && <p role="alert">{error}</p>}
      {legacyCount !== null && legacyCount > 0 && (
        <p role="status" className="baseline-warning">
          {legacyCount} legacy GUI pairs remain in SQLite (read-only). They were
          not copied to VR. Before adding a VR pair, review its paths, policy
          and baseline; no automatic overwrite or deletion is authorized.
        </p>
      )}
      {view === "pairs" && (
        <section className="profile-section">
          <h2>Profiles (VR)</h2>
          <ul>
            {profiles.map((p) => (
              <li key={p.id}>
                {p.name} · v{p.version}
              </li>
            ))}
          </ul>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void perform(async () => {
                setOutput(
                  await call("profile.add", undefined, {
                    name: profileName,
                    exclude: exclude
                      .split("\n")
                      .map((s) => s.trim())
                      .filter(Boolean),
                  }),
                );
                await refresh();
                setProfileName("");
              });
            }}
          >
            <h3>Create profile</h3>
            <label>
              Name{" "}
              <input
                required
                value={profileName}
                onChange={(e) => setProfileName(e.target.value)}
              />
            </label>
            <label>
              Exclude rules (one per line){" "}
              <textarea
                value={exclude}
                onChange={(e) => setExclude(e.target.value)}
              />
            </label>
            <button disabled={busy} type="submit">
              Create profile via VR
            </button>
          </form>
          <h2>Add a Private / Git pair</h2>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void perform(async () => {
                setOutput(
                  await call("pair.add", undefined, {
                    name,
                    private: privateRoot,
                    git: gitRoot,
                  }),
                );
                await refresh();
                setName("");
              });
            }}
          >
            <label>
              Name{" "}
              <input
                required
                value={name}
                onChange={(e) => {
                  setName(e.target.value);
                  setSetupReview(null);
                }}
              />
            </label>
            <label>
              Private path{" "}
              <input
                required
                value={privateRoot}
                onChange={(e) => {
                  setPrivateRoot(e.target.value);
                  setSetupReview(null);
                }}
              />
            </label>
            <label>
              Git worktree root{" "}
              <input
                required
                value={gitRoot}
                onChange={(e) => {
                  setGitRoot(e.target.value);
                  setSetupReview(null);
                }}
              />
            </label>
            <button disabled={busy} type="submit">
              Add via VR
            </button>
          </form>
          <h3>Start from a Private folder (Linux, system Git required)</h3>
          <p>
            Use a Git destination that does not exist yet. Preview first;
            creating it never copies files or publishes to GitHub.
          </p>
          <button
            disabled={busy || !name || !privateRoot || !gitRoot}
            onClick={() =>
              void perform(() =>
                previewSetup("project.init", undefined, {
                  name,
                  private: privateRoot,
                  git: gitRoot,
                }),
              )
            }
          >
            Preview new Git worktree and VR pair
          </button>
          {setupReview?.operation === "project.init" && (
            <button disabled={busy} onClick={() => void perform(applySetup)}>
              Confirm reviewed setup
            </button>
          )}
        </section>
      )}
      <section className="profile-section">
        <h2>Pairs (VR)</h2>
        <label>
          Choose pair{" "}
          <select
            value={selected}
            onChange={(e) => {
              setSelected(e.target.value);
              setReview(null);
              setSetupReview(null);
              setRecoveryReview(null);
              setIdentityReview(null);
            }}
          >
            <option value="">Select a VR pair</option>
            {pairs.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </label>
        {pairs
          .filter((p) => p.id === selected)
          .map((p) => (
            <div key={p.id}>
              <p>
                {p.privateRoot} ↔ {p.gitRoot} · {p.profileId}
              </p>
              {view === "git" && <LocalGitIdentityPanel pairId={p.id} />}
              {view === "pairs" && (
                <>
                  <VrExcludePreview
                    pair={p}
                    onApplied={() => {
                      void refresh().catch((e: unknown) =>
                        setError(apiErrorLabel(e)),
                      );
                    }}
                  />
                  <label>
                    Profile{" "}
                    <select
                      value={profileId}
                      onChange={(e) => setProfileId(e.target.value)}
                    >
                      <option value="">Choose profile</option>
                      {profiles.map((profile) => (
                        <option key={profile.id} value={profile.id}>
                          {profile.name}
                        </option>
                      ))}
                    </select>
                  </label>
                  <button
                    disabled={busy || !profileId}
                    onClick={() =>
                      void perform(async () => {
                        setOutput(
                          await call("pair.set-profile", p.id, {
                            profile: profileId,
                          }),
                        );
                        await refresh();
                      })
                    }
                  >
                    Set profile via VR
                  </button>
                  <button
                    disabled={busy}
                    onClick={() =>
                      void perform(async () => {
                        if (
                          !window.confirm(
                            `Unlink ${p.name}? Project files will not be deleted.`,
                          )
                        )
                          return;
                        setOutput(await call("pair.remove", p.id));
                        setSelected("");
                        await refresh();
                      })
                    }
                  >
                    Unlink pair
                  </button>
                </>
              )}
            </div>
          ))}
        {view === "sync" && (
          <div>
            <label>
              Direction{" "}
              <select
                value={direction}
                onChange={(e) => {
                  setDirection(e.target.value);
                  setReview(null);
                }}
              >
                <option value="bidirectional">Bidirectional</option>
                <option value="private-to-git">Private → Git</option>
                <option value="git-to-private">Git → Private</option>
              </select>
            </label>
            <button
              disabled={!selected || busy}
              onClick={() => void perform(plan)}
            >
              Save and review plan
            </button>
            <button
              disabled={!selected || busy}
              onClick={() =>
                void perform(async () => setOutput(await call("sync.pending")))
              }
            >
              Pending operations
            </button>
          </div>
        )}
        {view === "git" && (
          <div>
            <label>
              Paths (one per line; only explicitly selected paths)
              <textarea
                value={paths}
                onChange={(e) => setPaths(e.target.value)}
              />
            </label>
            <label>
              Commit message
              <input
                value={message}
                onChange={(e) => setMessage(e.target.value)}
              />
            </label>
            <label>
              Author name
              <input
                value={authorName}
                onChange={(e) => setAuthorName(e.target.value)}
              />
            </label>
            <label>
              Author email
              <input
                value={authorEmail}
                onChange={(e) => setAuthorEmail(e.target.value)}
              />
            </label>
            <button
              disabled={!selected || busy || !paths.trim()}
              onClick={() =>
                void perform(async () => {
                  const data = await call("git.stage", selected, {
                    paths: paths
                      .split("\n")
                      .map((s) => s.trim())
                      .filter(Boolean),
                  });
                  const id = (data as { plan?: { id?: string } }).plan?.id;
                  if (!id) throw new Error("VR returned no saved Git plan ID.");
                  await refreshPlans();
                  await reviewPlan("git", id);
                })
              }
            >
              Plan explicit staging
            </button>
            <button
              disabled={
                !selected ||
                busy ||
                !paths.trim() ||
                !message ||
                !authorName ||
                !authorEmail
              }
              onClick={() =>
                void perform(async () => {
                  if (
                    !window.confirm(
                      "Create an unsigned commit plan? Signing will be disabled for this commit.",
                    )
                  )
                    return;
                  const data = await call("git.commit", selected, {
                    paths: paths
                      .split("\n")
                      .map((s) => s.trim())
                      .filter(Boolean),
                    message,
                    authorName,
                    authorEmail,
                    unsigned: true,
                  });
                  const id = (data as { plan?: { id?: string } }).plan?.id;
                  if (!id) throw new Error("VR returned no saved Git plan ID.");
                  await refreshPlans();
                  await reviewPlan("git", id);
                })
              }
            >
              Plan explicit commit (unsigned)
            </button>
            <h3>Existing GitHub repository</h3>
            <p>
              Confirm the GitHub repository exists and is private outside VR.
              Attaching it does not create or verify it.
            </p>
            <label>
              GitHub owner
              <input
                value={owner}
                onChange={(e) => {
                  setOwner(e.target.value);
                  setSetupReview(null);
                }}
              />
            </label>
            <label>
              Repository
              <input
                value={repository}
                onChange={(e) => {
                  setRepository(e.target.value);
                  setSetupReview(null);
                }}
              />
            </label>
            <button
              disabled={!selected || !owner || !repository || busy}
              onClick={() =>
                void perform(() =>
                  previewSetup("git.attach-github", selected, {
                    owner,
                    repository,
                  }),
                )
              }
            >
              Preview origin attachment
            </button>
            {setupReview?.operation === "git.attach-github" && (
              <button disabled={busy} onClick={() => void perform(applySetup)}>
                Confirm reviewed origin
              </button>
            )}
            <label>
              Remote
              <input
                value={remote}
                onChange={(e) => {
                  setRemote(e.target.value);
                  setIdentityReview(null);
                }}
              />
            </label>
            <label>
              Branch
              <input
                value={branch}
                onChange={(e) => setBranch(e.target.value)}
              />
            </label>
            <label>
              Identity reference (not a token)
              <input
                value={identityRef}
                onChange={(e) => {
                  setIdentityRef(e.target.value);
                  setIdentityReview(null);
                }}
              />
            </label>
            <label>
              <input
                type="checkbox"
                checked={externalAuth}
                onChange={(e) => {
                  setExternalAuth(e.target.checked);
                  setIdentityReview(null);
                }}
              />
              Approve system Git / SSH authentication for this plan
            </label>
            <button
              disabled={!selected || busy || !remote || !identityRef}
              onClick={() =>
                void perform(async () => {
                  const data = await call("git.identity", selected);
                  setIdentityReview({
                    pair: selected,
                    remote,
                    reference: identityRef,
                    allowExternalAuth: externalAuth,
                    data,
                  });
                  setOutput(data);
                })
              }
            >
              Review local Git identity and origin fingerprint
            </button>
            {identityReview && (
              <button
                disabled={busy}
                onClick={() =>
                  void perform(async () => {
                    const {
                      pair,
                      remote: target,
                      reference,
                      allowExternalAuth,
                      data,
                    } = identityReview;
                    const fresh = await call("git.identity", pair);
                    if (JSON.stringify(fresh) !== JSON.stringify(data)) {
                      setIdentityReview(null);
                      setOutput(fresh);
                      throw new Error(
                        "Git identity changed. Review again before binding.",
                      );
                    }
                    if (
                      !window.confirm(
                        `Bind ${reference} to remote ${target}?\nThis is NOT proof of GitHub login. External authentication: ${allowExternalAuth ? "approved" : "not approved"}.`,
                      )
                    )
                      return;
                    const result = await call("git.identity-bind", pair, {
                      remote: target,
                      identityRef: reference,
                      allowExternalAuth,
                      confirm: true,
                    });
                    setIdentityReview(null);
                    setOutput(result);
                  })
                }
              >
                Confirm reviewed identity binding
              </button>
            )}
            {(["fetch", "pull", "push"] as const).map((op) => (
              <button
                key={op}
                disabled={
                  !selected || busy || !remote || !branch || !identityRef
                }
                onClick={() =>
                  void perform(async () => {
                    const data = await call(`git.${op}`, selected, {
                      remote,
                      branch,
                      identityRef,
                      allowExternalAuth: externalAuth,
                    });
                    const id = (data as { plan?: { id?: string } }).plan?.id;
                    if (!id)
                      throw new Error("VR returned no saved Git plan ID.");
                    await refreshPlans();
                    await reviewPlan("git", id);
                  })
                }
              >
                Plan {op}
              </button>
            ))}
            <button
              disabled={!selected || busy}
              onClick={() =>
                void perform(async () =>
                  setOutput(await call("git.status", selected)),
                )
              }
            >
              Git status
            </button>
            <button
              disabled={busy}
              onClick={() =>
                void perform(async () => setOutput(await call("git.pending")))
              }
            >
              Pending Git operations
            </button>
            <p>
              Review saved Git plans before applying. No implicit Git writes.
            </p>
            <label>
              Saved Git plan ID{" "}
              <input
                value={review?.kind === "git" ? review.id : ""}
                onChange={(e) =>
                  setReview(
                    e.target.value
                      ? { id: e.target.value, kind: "git", data: null }
                      : null,
                  )
                }
              />
            </label>
            <button
              disabled={!review || review.kind !== "git" || busy}
              onClick={() =>
                void perform(async () => {
                  if (review) {
                    await reviewPlan("git", review.id);
                  }
                })
              }
            >
              Review Git plan
            </button>
          </div>
        )}
        {view !== "pairs" && (
          <div>
            <h3>Interrupted VR operations</h3>
            <button
              disabled={busy}
              onClick={() =>
                void perform(async () =>
                  setOutput(await call(`${view}.pending`)),
                )
              }
            >
              Check pending operation
            </button>
            <label>
              Operation ID from pending record (use its original VR state
              directory){" "}
              <input
                value={recoveryId}
                onChange={(e) => {
                  setRecoveryId(e.target.value);
                  setRecoveryReview(null);
                }}
              />
            </label>
            <button
              disabled={busy || !recoveryId}
              onClick={() =>
                void perform(() => inspectRecovery(view, recoveryId))
              }
            >
              Inspect recovery journal
            </button>
            {recoveryReview?.kind === view && (
              <button disabled={busy} onClick={() => void perform(recover)}>
                Confirm reviewed recovery
              </button>
            )}
            <h3>Saved {view} plans (up to 100)</h3>
            <button disabled={busy} onClick={() => void perform(refreshPlans)}>
              Refresh saved plans
            </button>
            <ul>
              {savedPlans.map((p) => (
                <li key={p.id}>
                  {p.pairName} · {p.action ?? p.direction} · {p.createdAt} ·{" "}
                  {p.id}{" "}
                  <button
                    disabled={busy}
                    onClick={() => void perform(() => reviewPlan(view, p.id))}
                  >
                    Review saved plan {p.id}
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
        {review &&
          ((view === "sync" && review.kind === "sync") ||
            (view === "git" && review.kind === "git")) && (
            <button
              disabled={busy || review.data === null}
              onClick={() => void perform(apply)}
            >
              Confirm and apply reviewed plan
            </button>
          )}
        {output !== null && (
          <pre style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>
            {JSON.stringify(output, null, 2)}
          </pre>
        )}
      </section>
    </Page>
  );
}
