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

### Atlas candidate (Linux)

The Leptos CSR candidate provides the Atlas shell across Desk, Accounts, Agents & Tools, Journal, and the existing deep links. Desk supports project and Pair selection, an unsaved preview, local copy review, and a separate Final diff review. The candidate does not replace the default React app or implement every legacy action. Use Rust 1.89.0 with the `wasm32-unknown-unknown` target, Trunk 0.21.14, and the usual Linux Tauri/WebKitGTK development libraries. Trunk installs the lockfile-matched `wasm-bindgen` and its pinned `wasm-opt` tool on first build.

```bash
rustup target add wasm32-unknown-unknown --toolchain 1.89.0
bash scripts/atlas.sh serve          # http://127.0.0.1:1421/#/relay?projectId=r0-fixture
bash scripts/atlas.sh desktop-dev    # separate terminal, while Trunk is serving
bash scripts/atlas.sh build          # browser release assets in crates/vibehub-ui/dist/
bash scripts/atlas.sh desktop-build  # embeds those assets, no installer or signing
src-tauri/target/atlas-candidate/release/VibeHub
```

Plain browsers never invoke Tauri. Select Lumen, Orbit, Quartz, or Ember to test success, conflict, unavailable capability, or read failure; Pearl and Nova cover zero-copy and unknown-result reviews. Desktop uses a separate application data directory and VR store. It starts with an empty catalog and does not load the legacy command table, recover on startup, or import stable data.

Environment opens the candidate’s `/settings` page. Its theme applies for the current Atlas session, without changing stable preferences. Returning keeps the same project and Pair but does not restore any approval. Finder opens known legacy deep links inside Atlas. Secondary pages show the current scope, available records or prerequisites and link to related functions; legacy-only operations remain unavailable in the candidate.

**Accounts** shows local Git authors and offline VR account records when the approved VR supports account listing. **Agents & Tools** shows recorded inventory without doing a new scan. **Journal** searches the current window’s handoff receipts; local tasks are separate. From Desk, select the **Snapshots** boundary to check the local version index and archive presence without a Pair. The check does not validate ZIP contents or restore files.

From Desk, **Browse projects** searches the visible registration index across pages, **Project center** shows the recorded folder and Pair diagnostics, and **View Pairs** lets you select a matched target. Return to the original Desk or Relay URL with the selected Pair for the current session. A URL by itself never selects a Pair. The Pairs page shows the selected VR Pair’s recorded roots and Profile ID from the last offline check. **Hub Pair records** is a separate SQLite section scoped to the current project. **Preview unlink impact** shows the linked projects, the Hub Profile and its other references, and any Hub sync manifest that legacy unlinking would remove. It changes nothing and does not select a VR Pair. Hub unlink, one-way Hub Pair creation and editing, and shared Profile listing, reference preview, and creation are available through their existing reviews. Shared Profile editing and removal and two-way authorization remain out of scope. Use **Review hide project** in Project center and **Projects → Hidden → Review restore** to change catalog visibility. Hiding clears the current Atlas selection without deleting files or changing VR Pairs. Restoring does not restore selection or approvals.

In **Project center**, use **Edit name, labels and favorite** to review index metadata changes before confirming. The registered path, workspace and Pair do not change. A concurrent edit requires a fresh review; if readback cannot be verified, Atlas does not retry.

In the Linux candidate, use **Project center → Relocate project** to point an existing record at a same-name folder inside another enabled, registered workspace. Review the previous location and the resolved destination before confirming. Only the catalog changes: no files are moved, no VR Pair or baseline is changed, and any Pair must be selected again after matching is rechecked. If readback is inconclusive, check the recorded folder and Pair diagnostics instead of retrying. In simulation, try **Lumen → Relocation workspace**.

From **Projects → Register an existing folder**, select an enabled registered workspace, then enter a name and a relative folder such as `projects/my-project`. Review the resolved path and confirm once. After catalog readback, Atlas opens the new Project center. Registration does not create folders, initialize Git or snapshots, or select a Pair. If no usable workspace is registered, Atlas does not create one here. In browser simulation, use `import-ready` to try registration without touching the filesystem.

With a project and Pair selected, type `Prepare a handoff` or choose **Suggest a handoff brief**. Using the offline brief creates a session draft, not a plan or approval. Open the review, then follow the separate copy and Final diff steps. A recorded receipt opens its Journal detail and can return to the same Pair while that scope remains selected. The receipt link is valid only in the window that recorded it.

For a separate rules review, type `Exclude scratch/` and use the brief. It can bind a new profile to the selected Pair only, after confirmation and readback. It does not delete existing files or edit snapshot settings. Return to the Pair and inspect a fresh handoff preview. If VR reports that the previous baseline needs review after the profile change, Atlas stops; it does not reset or rebind the baseline. In the browser, choose **Lumen · exclusion exercise** to try an unapplied rule.

For a different folder, open **View Pairs**, select the intended matched VR Pair, and use **Add a directory exclusion**. Enter a literal project-relative directory such as `docs/drafts` (no wildcards or trailing slash). Atlas reviews the generated `docs/drafts/**` rule and binds a new Profile to that Pair only. The existing Profile and other Pairs are unchanged. Cancel or leave the Pair page to discard an unused review. As with the `scratch/` shortcut, a blocked baseline is reported, not reset.

“Inspect preview” does not save a plan or copy. “Build copy review” saves the VR plan; only explicit native confirmation can copy to the selected Pair. The candidate checks readback before reporting success, then opens a separate Final diff review. It never stages or pushes. Unknown copy outcomes block a new copy; check existing evidence rather than retrying. Receipts in the Atlas Journal are window-session only, not a persistent audit log.

The embedded executable does not need the Trunk server. The Atlas quality job runs `tests/scripts/atlas-r0.py` against Chromium and the Linux WebKitGTK host. To exercise Desk against a real local VR, run the following from a Linux graphical session with `tauri-driver` and `WebKitWebDriver` on `PATH`. The script seeds a disposable catalog and worktree, drives the embedded candidate, and checks that preview left the worktree, index, HEAD, VR registry, and saved plans unchanged.

```bash
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr
# Verify Atlas navigation and directories, Lumen copy/readback/receipt, and Orbit conflict blocking in disposable fixtures:
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --handoff
# Verify directory paging, VR Pair details and a separate read-only Hub unlink preview:
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --catalog
# Verify cancellation, duplicate paths and one catalog-only write in disposable data:
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --register
# Verify reviewed metadata changes without touching project files or the Pair:
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --metadata
# Verify reviewed hide/restore without touching the worktree or VR configuration:
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --visibility
# Verify relocation review, boundary rejection, readback and fresh Pair matching:
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --relocate
# Verify the advanced directory review and current-Pair-only Profile binding:
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --pair-directory
# Hub unlink: delete only the reviewed disposable SQLite Pair and its manifest, not VR data.
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --hub-unlink
# Hub creation: add one reviewed SQLite Pair and its audit, without starting sync or creating a VR Pair.
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --hub-create
# Hub edit: update a manifest-protected record and a record without a manifest; keep all manifests intact.
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --hub-edit
# Shared Hub Profiles: seed once with VR, then verify read-only reference impact with the fixture VR executable unavailable.
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --hub-profiles
# Shared Profile creation: save one reviewed v1 and its audit, without invoking VR or changing Pair bindings.
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --profile-create
# Verify a current-Pair rule change and the existing-baseline guard (no copy or reset):
bash scripts/verify-atlas-desktop.sh src-tauri/target/atlas-candidate/release/VibeHub /path/to/local/vr --exclude
```

For local A0 evidence, use `--measure` instead of `--handoff` and set `ATLAS_A0_OUTPUT` to a local results directory. This mode walks the candidate's deep links, uses a second unpaired fixture to measure project switching, and reports five Linux process starts, descendant PSS/RSS, and two instrumented DOM interactions. To compare with the original React build and local Atlas reference, run `python3 tests/scripts/atlas-a0.py --driver http://127.0.0.1:9515 --viewport WIDTH HEIGHT --out YOUR_RESULTS_DIR` against a running ChromeDriver, using the `viewport` recorded in `desktop-routes.json`. The browser comparison requires both production frontends and the local private reference; it is not a public CI dependency.

The existing backend copy and Final diff regression remains independently runnable with `bash scripts/verify-relay-handoff.sh /path/to/local/vr`.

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
