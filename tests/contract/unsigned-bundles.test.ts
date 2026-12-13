import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import {
  mkdtempSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const stage = (root: string, out: string, platform: string, formats: string) =>
  spawnSync(
    process.execPath,
    ["scripts/release/stage-test-bundles.mjs", root, out, platform, formats],
    { encoding: "utf8" },
  );

describe("unsigned installer staging", () => {
  it("checksums only the expected, nonempty installers", () => {
    const root = mkdtempSync(join(tmpdir(), "unsigned-bundles-"));
    try {
      const bundle = join(root, "bundle");
      const out = join(root, "staged");
      for (const [folder, name] of [
        ["msi", "VibeHub.msi"],
        ["nsis", "VibeHub-setup.exe"],
      ]) {
        mkdirSync(join(bundle, folder), { recursive: true });
        writeFileSync(join(bundle, folder, name), name);
      }
      expect(stage(bundle, out, "windows-x64", "msi,exe").status).toBe(0);
      const sums = readFileSync(
        join(out, "SHA256SUMS-windows-x64.txt"),
        "utf8",
      );
      expect(sums.trim().split("\n")).toHaveLength(2);
      for (const name of ["VibeHub.msi", "VibeHub-setup.exe"]) {
        expect(readFileSync(join(out, name), "utf8")).toBe(name);
        expect(sums).toContain(
          `${createHash("sha256").update(name).digest("hex")}  ${name}`,
        );
      }
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  it("rejects a missing installer or a subset of the expected formats", () => {
    const root = mkdtempSync(join(tmpdir(), "unsigned-bundles-"));
    try {
      mkdirSync(join(root, "msi"));
      writeFileSync(join(root, "msi", "VibeHub.msi"), "fixture");
      expect(
        stage(root, join(root, "out"), "windows-x64", "msi").status,
      ).not.toBe(0);
      expect(
        stage(root, join(root, "out"), "windows-x64", "msi,exe").status,
      ).not.toBe(0);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
