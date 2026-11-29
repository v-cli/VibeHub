/// <reference types="node" />

import { readFileSync } from "node:fs";
import { join } from "node:path";
import businessError from "../../src-tauri/tests/fixtures/protocol/business-error.json";
import capabilities from "../../src-tauri/tests/fixtures/protocol/capabilities-v1.json";
import missingField from "../../src-tauri/tests/fixtures/protocol/missing-field.json";
import protocolMismatch from "../../src-tauri/tests/fixtures/protocol/protocol-mismatch.json";
import success from "../../src-tauri/tests/fixtures/protocol/success.json";
import unknownField from "../../src-tauri/tests/fixtures/protocol/unknown-field.json";
import {
  parseCapabilities,
  parseEventStream,
  parseToolProtocolResult,
  requireCompatibleProtocol,
} from "./protocol-schema";

function fixtureText(name: string): string {
  return readFileSync(
    join(process.cwd(), "src-tauri", "tests", "fixtures", "protocol", name),
    "utf8",
  );
}

describe("Protocol v1 shared fixtures", () => {
  it("accepts valid success and business-error results", () => {
    expect(parseToolProtocolResult(success).ok).toBe(true);
    const failure = parseToolProtocolResult(businessError);
    expect(failure.ok).toBe(false);
    expect(failure.error?.code).toBe("AUTH_REQUIRED");
  });

  it("rejects a result with a missing required field", () => {
    expect(() => parseToolProtocolResult(missingField)).toThrow(
      /missing required field/,
    );
  });

  it("accepts unknown fields for forward compatibility", () => {
    const result = parseToolProtocolResult(unknownField);
    expect(result.protocolVersion).toMatch(/^1\./);
    expect(() =>
      requireCompatibleProtocol(result.protocolVersion),
    ).not.toThrow();
  });

  it("rejects an incompatible major protocol version", () => {
    const result = parseToolProtocolResult(protocolMismatch);
    expect(() => requireCompatibleProtocol(result.protocolVersion)).toThrow(
      /unsupported protocol/,
    );
  });

  it("validates capabilities and ignores future fields", () => {
    expect(parseCapabilities(capabilities).tool).toBe("vr");
  });

  it("accepts valid progress and warning streams", () => {
    expect(parseEventStream(fixtureText("progress.jsonl"))).toHaveLength(3);
    expect(
      parseEventStream(fixtureText("warning-and-completed.jsonl"))[1]?.type,
    ).toBe("warning");
  });

  it("rejects malformed JSONL", () => {
    expect(() => parseEventStream(fixtureText("malformed.jsonl"))).toThrow(
      /not valid JSON/,
    );
  });
});
