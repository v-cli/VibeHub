import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

// Browser fixtures only: no Tauri process, real project data, or remote writes.
const chrome =
  process.env.CHROME_BIN ??
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
if (!existsSync(chrome))
  throw new Error("Set CHROME_BIN to a Chrome/Chromium executable");
const output = resolve(process.argv[2] ?? ".ref/ux-phase-0/baselines");
const profile = mkdtempSync(join(tmpdir(), "vibehub-ux-baseline-"));
const port = 1439;
const origin = `http://127.0.0.1:${port}`;
const server = spawn(
  process.execPath,
  [
    "node_modules/vite/bin/vite.js",
    "--host",
    "127.0.0.1",
    "--port",
    String(port),
    "--strictPort",
  ],
  { stdio: "pipe" },
);
let serverError;
let serverExited = false;
let serverLog = "";
server.on("error", (error) => {
  serverError = error;
});
server.on("exit", () => {
  serverExited = true;
});
server.stderr.on("data", (chunk) => {
  serverLog += chunk;
});
try {
  let ready = false;
  for (let attempt = 0; attempt < 50; attempt++) {
    await delay(200);
    if (serverError || serverExited) throw serverError ?? new Error(serverLog);
    try {
      const response = await globalThis.fetch(`${origin}/tests/ux-baseline/`);
      if (response.ok) {
        ready = true;
        break;
      }
    } catch {
      /* Wait for our isolated dev server. */
    }
  }
  if (!ready) throw new Error("Baseline server did not become ready");
  mkdirSync(output, { recursive: true });
  const captures = [];
  for (const scenario of [
    "empty",
    "normal",
    "missing-tools",
    "failure",
    "narrow",
    "collapsed",
  ]) {
    const size = scenario === "narrow" ? [390, 844] : [1440, 1000];
    const url = `${origin}/tests/ux-baseline/?scenario=${scenario}`;
    const file = `${scenario}.png`;
    const result = spawnSync(
      chrome,
      [
        "--headless",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        `--user-data-dir=${profile}`,
        "--hide-scrollbars",
        `--window-size=${size.join(",")}`,
        "--virtual-time-budget=6000",
        `--screenshot=${join(output, file)}`,
        url,
      ],
      { encoding: "utf8", timeout: 30_000 },
    );
    if (result.error || result.status !== 0)
      throw result.error ?? new Error(result.stderr);
    captures.push({
      scenario,
      file,
      windowSize: size,
      sha256: createHash("sha256")
        .update(readFileSync(join(output, file)))
        .digest("hex"),
    });
  }
  writeFileSync(
    join(output, "manifest.json"),
    `${JSON.stringify({ capturedAt: new Date().toISOString(), evidence: "browser-fixture-only; NOT desktop capability evidence", locale: "zh-CN", theme: "light", browser: spawnSync(chrome, ["--version"], { encoding: "utf8" }).stdout.trim(), captures }, null, 2)}\n`,
  );
  console.log(
    `Saved six browser-only baselines to ${output}; inspect images manually.`,
  );
} finally {
  server.kill();
  rmSync(profile, { recursive: true, force: true });
}
