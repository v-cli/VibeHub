/// <reference types="node" />

import { afterAll } from "vitest";
import { closeSync, mkdtempSync, openSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const isolatedHome = mkdtempSync(join(tmpdir(), "vibegui-tests-"));
const gitConfig = join(isolatedHome, "gitconfig");
closeSync(openSync(gitConfig, "w"));

process.env.VIBE_HOME = isolatedHome;
process.env.GIT_CONFIG_NOSYSTEM = "1";
process.env.GIT_CONFIG_GLOBAL = gitConfig;
process.env.GIT_TERMINAL_PROMPT = "0";

// Tests must use mocks for mutating Git/tool operations. This environment also
// prevents an accidental command from consulting system or user credentials.
afterAll(() => {
  rmSync(isolatedHome, { force: true, recursive: true });
});
