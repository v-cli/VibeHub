import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { arch, platform, release } from "node:os";
import { join } from "node:path";

const outputDirectory = "test-results";
const output = join(outputDirectory, "core-mvp-e2e.json");
const startedAt = new Date();
const command = [
  "test",
  "--manifest-path",
  "src-tauri/Cargo.toml",
  "--no-default-features",
  "--features",
  "test-fixtures",
  "--test",
  "core_mvp_e2e",
];
const result = spawnSync("cargo", command, {
  env: process.env,
  encoding: "utf8",
  stdio: ["ignore", "pipe", "pipe"],
});
process.stdout.write(result.stdout ?? "");
process.stderr.write(result.stderr ?? "");

const status = result.error || result.status !== 0 ? "failed" : "passed";
const safeTail = `${result.stdout ?? ""}\n${result.stderr ?? ""}`
  .split(/\r?\n/)
  .filter(Boolean)
  .slice(-80)
  .join("\n");
mkdirSync(outputDirectory, { recursive: true });
writeFileSync(
  output,
  `${JSON.stringify(
    {
      suite: "core-mvp-e2e",
      status,
      startedAt: startedAt.toISOString(),
      finishedAt: new Date().toISOString(),
      command: `cargo ${command.join(" ")}`,
      runtime: {
        platform: platform(),
        release: release(),
        arch: arch(),
        node: process.version,
      },
      scenarios: [
        "A: workspace discovery and project index",
        "B: sensitive .env safe sync",
        "C: pre-sync vv snapshot protocol",
        "D: Personal/Work identity-bound push",
        "E: network/auth recovery and redaction",
        "restart, migration, interrupted task recovery",
      ],
      isolation: {
        temporaryVibeHome: true,
        realGitConfig: false,
        realSsh: false,
        realKeyring: false,
        realRemoteMutation: false,
      },
      outputTail: safeTail,
    },
    null,
    2,
  )}\n`,
);
console.log(`Wrote ${output}`);

const scan = spawnSync(
  process.execPath,
  ["tests/scripts/scan-artifacts.mjs", outputDirectory],
  { stdio: "inherit" },
);
if (result.error) console.error(result.error.message);
if (scan.error) console.error(scan.error.message);
process.exit(result.status !== 0 || result.error || scan.status !== 0 ? 1 : 0);
