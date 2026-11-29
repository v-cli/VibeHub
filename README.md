# VibeHub

VibeHub is the local desktop control panel for the v-cli family. It uses CLI tools behind a least-privilege, reviewable interface with no telemetry by default. Private workspaces, Git workspaces, VibeVersion archives, and remote repositories are separate destinations.

## Install and get started

Download the installer for your platform from [VibeHub Releases](https://github.com/v-cli/VibeHub/releases). Check the release notes for supported systems, signatures, and checksums. The application ID is `com.v-cli.vibehub`; it does not import or delete data from earlier test IDs.

1. Open Tools and verify the CLI paths and versions. Install system Git and `vr` for Protocol 2 workflows, `vv` for archives, and `gh` for browser-based GitHub authorization.
2. Add your local workspace, then pair the private project with a separate Git working tree. Pairing does not copy files or create a remote.
3. Preview the sync and review its paths and conflicts before applying. Sync only updates the working tree; it does not stage, commit, or push. Review `git diff` and verify the remote, branch, and account before publishing.

## Development

Use Node.js 22.20 or later as specified in `package.json`, pnpm 11, Rust 1.88.0 as pinned by `rust-toolchain.toml`, and the Tauri 2 native build prerequisites for your platform. Desktop builds on macOS need the Xcode command-line tools; Windows needs the Visual Studio C++ Build Tools and Windows SDK.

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

VibeVersion discovery reads external ZIP metadata from `VibeVersions/<project>--<UUID>/index.json`. The root is selected from `VV_ARCHIVE_ROOT`, project settings, global settings, then Documents. The application does not extract ZIPs or recover them into a project. `available` only indicates file presence, not integrity or cloud upload. Use `vv list --rescan` to rebuild a missing index.

The VR Pairs, Sync, and Git screens share the `vr` binary and its Protocol 2 state. They do not migrate older SQLite Pair IDs. Local and Git writes depend on the installed `vr` version and platform; see `vr capabilities`. The Linux contract test at `scripts/verify-vr-protocol2.sh` uses an isolated local bare remote, not GitHub authentication or repository visibility.

The separate Git & Remotes screen can authorize GitHub through the installed `gh` CLI and system credential helper. Bind each Pair and Remote separately; `_GitOps_<account>_` is a naming convention, not an identity binding. Review the selected destination, branch, identity, and diff before confirming an operation.

## License

Apache-2.0. See [LICENSE](LICENSE).
