import { closeSync, mkdtempSync, openSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const mode = process.argv[2] ?? "quality";
const isolatedHome = mkdtempSync(join(tmpdir(), "vibehub-rust-tests-"));
const gitConfig = join(isolatedHome, "gitconfig");
closeSync(openSync(gitConfig, "w"));

const env = {
  ...process.env,
  VIBE_HOME: isolatedHome,
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_CONFIG_GLOBAL: gitConfig,
  GIT_TERMINAL_PROMPT: "0",
};
const manifest = "src-tauri/Cargo.toml";

const commands =
  mode === "contracts"
    ? [
        [
          "test",
          "--manifest-path",
          manifest,
          "--no-default-features",
          "--test",
          "protocol_contract",
        ],
      ]
    : [
        ["fmt", "--manifest-path", manifest, "--check"],
        [
          "clippy",
          "--manifest-path",
          manifest,
          "--all-targets",
          "--no-default-features",
          "--features",
          "test-fixtures",
          "--",
          "-D",
          "warnings",
        ],
        [
          "test",
          "--manifest-path",
          manifest,
          "--no-default-features",
          "--features",
          "test-fixtures",
        ],
      ];

try {
  for (const args of commands) {
    const result = spawnSync("cargo", args, { env, stdio: "inherit" });
    if (result.error) throw result.error;
    if (result.status !== 0) process.exit(result.status ?? 1);
  }
} finally {
  rmSync(isolatedHome, { force: true, recursive: true });
}
