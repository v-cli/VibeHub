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

  it("limits repository write permission to publication", () => {
    const release = workflow("release");
    expect(release.permissions.contents).toBe("read");
    expect(release.jobs.publish.permissions.contents).toBe("write");
  });
});
