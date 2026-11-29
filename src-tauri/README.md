# vibehub

Rust backend and desktop binary for [VibeHub](https://github.com/v-cli/VibeHub). Most users should obtain the signed installer for their platform from the project's releases. This crate requires Rust 1.88 and the native Tauri 2 build dependencies. The library target is `vibehub_lib`; it is not a separate package or a stable SDK.

Packagers: run `pnpm install --frozen-lockfile` then `bash scripts/release/check-crate.sh` in a clean Linux release checkout. The script rebuilds the frontend, checks that only `dist/` and Cargo-generated metadata are untracked archive inputs, and verifies the actual crate. The archive includes the compiled `dist/` assets; building the packaged application does not require Node or a sibling checkout. The default `custom-protocol` feature embeds the production UI; do not enable `test-fixtures` in a distribution build. License: Apache-2.0.
