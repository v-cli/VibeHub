# VibeHub

VibeHub is the local desktop control panel for the v-cli family. It uses CLI tools behind a least-privilege, reviewable interface with no telemetry by default. Private workspaces, Git workspaces, VibeVersion archives, and remote repositories are separate destinations.

## Install and get started

Download the installer for your platform from [VibeHub Releases](https://github.com/v-cli/VibeHub/releases). Check the release notes for supported systems, signatures, and checksums. The application ID is `com.v-cli.vibehub`; it does not import or delete data from earlier test IDs.

VibeHub opens the **Relay** workbench: **Desk**, **Journal**, **Agents & Tools**, and **Accounts**. Use **More** to reach project and workspace management or the previous Dashboard. A browser development session uses sample data; the desktop uses registered local projects and offers a separate offline simulation.

1. Open **Agents & Tools** to inspect the local inventory. Install system Git and `vr` for Protocol 2 workflows, `vv` for archives, and `gh` for browser-based GitHub authorization. Use **More → CLI Tools** to approve or refresh tools when needed.
2. Add a local workspace and register a project, then pick it in **Desk**. Local archives do not require a Git Pair. To hand off files, pair the private project with a separate Git working tree; pairing does not copy files or create a remote.
3. Review handoff paths and conflicts before applying. Handoff only updates the working tree; it does not stage, commit, or push. Review the final Git diff and verify the remote, branch, and account before publishing.

## Development

Use Node.js 22.20 or later as specified in `package.json`, pnpm 11, Rust 1.89.0 as pinned by `rust-toolchain.toml`, and the Tauri 2 native build prerequisites for your platform. Desktop builds on macOS need the Xcode command-line tools; Windows needs the Visual Studio C++ Build Tools and Windows SDK.

```sh
pnpm install --frozen-lockfile
pnpm check:frontend
pnpm check:rust
pnpm check:contracts
pnpm check
```

Run `pnpm dev` for browser development or `pnpm tauri dev` for the desktop app. `pnpm tauri build --no-bundle` is an unsigned build check; it does not validate signing, notarization, updates, or recovery. Run the native checks on each target platform; do not count skipped checks as passing.

## Runtime data and integration

When set, `VIBE_HOME` makes `${VIBE_HOME}/bin` a trusted tool location and places SQLite at `${VIBE_HOME}/gui/vibegui.sqlite3`. Otherwise the app uses the platform data directory. A tool found on PATH is not trusted merely because its name matches. SQLite stores references and redacted identity metadata, not tokens, passwords, or private keys.

VibeVersion discovery reads external ZIP metadata from `VibeVersions/<project>--<UUID>/index.json`. The root is selected from `VV_ARCHIVE_ROOT`, project settings, global settings, then Documents. The application does not extract ZIPs or recover them into a project. Open a project's Snapshots page to distinguish a missing archive folder, a missing/unreadable index, and missing or unavailable ZIPs listed by a readable index. A present ZIP is explicitly marked **not verified**; the catalog does not validate archive contents or confirm cloud upload. If the index is missing, check the location first; use `vv list --rescan` manually in the project only if you intend to rebuild it.

The VR Pairs, Sync, and Git screens share the `vr` binary and its Protocol 2 state. They do not migrate older SQLite Pair IDs. Local and Git writes depend on the installed `vr` version and platform; see `vr capabilities`. The Linux contract test at `scripts/verify-vr-protocol2.sh` uses an isolated local bare remote, not GitHub authentication or repository visibility.

On Linux, the VR Pair view can preview and apply one exclude rule when the installed VR advertises `profile.preview-exclude` and `profile.apply-exclude`. Review either a new profile for the selected Pair or all Pairs sharing the current named profile. Confirmation expires after five minutes, and the controller reads the result back before reporting success. After an uncertain result, inspect the active profile before trying again. The change updates VR settings only; it does not remove anything from a worktree or Git history.

The separate Git & Remotes screen can authorize GitHub through the installed `gh` CLI and system credential helper. Bind each Pair and Remote separately; `_GitOps_<account>_` is a naming convention, not an identity binding. Review the selected destination, branch, identity, and diff before confirming an operation.

## Preview and save a local VV archive

On Linux, refresh an approved VV binary in **CLI Tools**. In a project's **Snapshots** view, **Preview save scope** uses read-only `save-preview`; a missing index means this preview cannot check for unindexed tags and does not rebuild anything.

If VV also advertises `save-review` and `save-apply`, enter an explicit tag and message, then choose **Review local save**. Inspect the complete file list, archive destination, and `VERSION` impact before confirming. Confirmation is single-use, expires after five minutes, and is discarded when you change the input or cancel. Hub invokes only the local reviewed save: no AI, hooks, cloud copy, or restore. A successful readback checks the ZIP's presence, index entry and `VERSION`; it does not reopen or rehash the ZIP. If ZIP publication was partial or the outcome is uncertain, inspect the archive and metadata before attempting another save; Hub does not retry automatically.

## Inspect local Git identity

On Linux, select a VR Pair in **Git → Inspect local Git identity**. This separates repository-local Git author settings (not global or session overrides), the optional VR author binding, the `github.com` username recorded by an approved `gh`, and VR's fetch/push bindings. The `gh` record is read with `gh config get user`; it may differ from a VR route account and does not confirm a login. Missing, stale, and legacy bindings are not treated as verified. The view does not query credentials, refresh tokens, or contact the remote.

## Inspect ACF project access

On Linux, prepare a trusted ACF executable using the same approved CLI path policy as the other family tools, and refresh **Agent Context Forge** in **CLI Tools**. Then open a registered project in **Project Center** and select **Inspect ACF access**. The panel shows the existing mount and grant list. An active mount also permits **Explain source selection**, which asks ACF for paths and reasons for a goal. It does not return source text to Hub or send anything to the proposal assistant. Hub never creates, attaches, updates, or detaches a mount. The GUI and CLI must use the same ACF storage environment to see the same grants. Task checkpoints and memory are not exposed.

## Offline command-risk assessment

Refresh a trusted VC executable in **CLI Tools** and open **Extensions → Offline command-risk assessment**. Hub calls `vc analyze` only when the CLI explicitly advertises that operation as read-only and offline. The report is a heuristic estimate, not an execution approval. No project configuration, credentials, provider request, generated command, or execution is involved. Older VC versions without `analyze` receive a compatibility error rather than falling back to `vc explain`.

## Offline proposal prototype

The Pair exclusion form and **CLI Tools → Local CLI descriptors** offer an optional offline assistant. It is a deterministic prototype, not a connected model. Try `exclude .docs-private/` or the exact label of an enabled local operation (for example, `Show top-level JSON keys`). The assistant can fill the exclude field or mark an existing tool action. It does not choose a write scope, open the file picker, preview changes, or execute any operation. Continue with the ordinary review, approval, or file selection yourself. Requests and suggestions are not saved or sent to a provider.

## License

Apache-2.0. See [LICENSE](LICENSE).
