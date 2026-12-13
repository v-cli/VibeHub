import { readFileSync } from "node:fs";
import { parse } from "yaml";
import { describe, expect, it } from "vitest";

const workflow = (name: string) =>
  parse(readFileSync(`.github/workflows/${name}.yml`, "utf8"));

describe("release quality boundary", () => {
  it("runs the local reusable quality workflow for the release commit", () => {
    const quality = workflow("quality");
    const release = workflow("release");
    expect(quality.on).toHaveProperty("workflow_call");
    expect(release.jobs.quality.uses).toBe("./.github/workflows/quality.yml");
    expect(release.jobs.build.needs).toBe("quality");
    expect(release.jobs.publish.needs).toEqual(["quality", "build"]);
    for (const job of Object.values(quality.jobs) as Array<{
      steps: Array<{ uses?: string; with?: { ref?: string } }>;
    }>) {
      const checkout = job.steps.find((step) =>
        step.uses?.startsWith("actions/checkout@"),
      );
      expect(checkout).toBeDefined();
      expect(checkout?.with?.ref).toBeUndefined();
    }
    expect(release.jobs.build.if).toBeUndefined();
    expect(release.jobs.publish.if).toBeUndefined();
  });

  it("keeps unsigned platform assets separate and requires quality before staging", () => {
    const release = workflow("release");
    const unsigned = workflow("unsigned-release");
    expect(release.on.push.tags).toContain("!v*-unsigned");
    expect(unsigned.on.push.tags).toEqual(["v*-unsigned"]);
    expect(unsigned.permissions.contents).toBe("read");
    expect(unsigned.jobs.quality.uses).toBe("./.github/workflows/quality.yml");
    expect(unsigned.jobs.build.needs).toBe("quality");
    expect(unsigned.jobs.publish.needs).toEqual(["quality", "build"]);
    expect(unsigned.jobs.publish.permissions.contents).toBe("write");
    const matrix = unsigned.jobs.build.strategy.matrix.include;
    expect(matrix.map((row: { bundles: string }) => row.bundles)).toEqual([
      "msi,nsis",
      "app,dmg",
      "appimage,deb,rpm",
    ]);
    expect(
      unsigned.jobs.build.steps.some((step: { run?: string }) =>
        step.run?.includes("--no-sign"),
      ),
    ).toBe(true);
    expect(
      unsigned.jobs.build.steps.some(
        (step: { env?: Record<string, string> }) =>
          step.env?.APPLE_SIGNING_IDENTITY === "-",
      ),
    ).toBe(true);
    expect(
      readFileSync(".github/workflows/unsigned-release.yml", "utf8"),
    ).not.toContain("secrets.");
    const stage = unsigned.jobs.publish.steps.find((step: { uses?: string }) =>
      step.uses?.startsWith("softprops/action-gh-release"),
    );
    expect(stage.with).toMatchObject({
      draft: true,
      prerelease: false,
      make_latest: "false",
    });
    expect(
      JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).bundle
        .createUpdaterArtifacts,
    ).toBe(false);
  });

  it("limits repository write permission to publication", () => {
    const release = workflow("release");
    expect(release.permissions.contents).toBe("read");
    expect(release.jobs.publish.permissions.contents).toBe("write");
  });
});
