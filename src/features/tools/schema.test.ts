import { describe, expect, it } from "vitest";
import type { ToolCommandSpec } from "../../lib/ipc/types";
import {
  commandPreview,
  redactToolArguments,
  validateToolArguments,
} from "./schema";

const command: ToolCommandSpec = {
  name: "push",
  title: "Push",
  description: "test",
  readOnly: false,
  dangerous: true,
  supportsDryRun: true,
  supportsStream: true,
  supportsCancel: true,
  arguments: [
    {
      id: "remote",
      label: "Remote",
      type: "enum",
      required: true,
      options: [{ value: "origin", label: "origin" }],
    },
    { id: "retries", label: "Retries", type: "number", minimum: 0, maximum: 3 },
    {
      id: "token",
      label: "Token",
      type: "string",
      required: true,
      sensitive: true,
    },
  ],
};

describe("tool schema safety", () => {
  it("rejects unknown fields and invalid enum/number values", () => {
    expect(
      validateToolArguments(command, {
        remote: "other",
        retries: 4,
        token: "x",
        shell: "rm",
      }),
    ).toEqual({
      shell: "UNKNOWN_FIELD",
      remote: "INVALID_ENUM",
      retries: "ABOVE_MAXIMUM",
    });
  });

  it("never exposes sensitive values in preview or history", () => {
    const values = { remote: "origin", retries: 1, token: "super-secret" };
    expect(commandPreview("git", command, values, true)).toContain(
      "[REDACTED]",
    );
    expect(commandPreview("git", command, values, true)).not.toContain(
      "super-secret",
    );
    expect(redactToolArguments(command, values)).toEqual({
      remote: "origin",
      retries: 1,
      token: "[REDACTED]",
    });
  });
});
