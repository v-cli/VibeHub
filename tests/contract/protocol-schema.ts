export type JsonObject = Record<string, unknown>;

export interface ProtocolWarning {
  code: string;
  message: string;
  details?: JsonObject;
}

export interface ProtocolError {
  code: string;
  message: string;
  retryable: boolean;
  details: JsonObject;
}

export interface ToolProtocolResult {
  protocolVersion: string;
  tool: string;
  toolVersion: string;
  requestId: string;
  ok: boolean;
  data: unknown;
  warnings: ProtocolWarning[];
  error: ProtocolError | null;
}

export interface ProtocolEvent extends JsonObject {
  type: string;
  requestId: string;
  sequence: number;
}

const terminalEventTypes = new Set(["completed", "failed", "cancelled"]);

function isObject(value: unknown): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function hasOwn(value: JsonObject, key: string): boolean {
  return Object.prototype.hasOwnProperty.call(value, key);
}

function requireString(value: JsonObject, key: string): string {
  const field = value[key];
  if (typeof field !== "string") {
    throw new Error(`${key} must be a string`);
  }
  return field;
}

function parseWarning(value: unknown): ProtocolWarning {
  if (!isObject(value)) throw new Error("warning must be an object");
  const details = value.details;
  if (details !== undefined && !isObject(details)) {
    throw new Error("warning.details must be an object");
  }
  return {
    code: requireString(value, "code"),
    message: requireString(value, "message"),
    ...(details === undefined ? {} : { details }),
  };
}

function parseError(value: unknown): ProtocolError {
  if (!isObject(value)) throw new Error("error must be an object");
  if (typeof value.retryable !== "boolean") {
    throw new Error("error.retryable must be a boolean");
  }
  if (!isObject(value.details)) {
    throw new Error("error.details must be an object");
  }
  return {
    code: requireString(value, "code"),
    message: requireString(value, "message"),
    retryable: value.retryable,
    details: value.details,
  };
}

export function parseToolProtocolResult(value: unknown): ToolProtocolResult {
  if (!isObject(value)) throw new Error("result must be an object");

  for (const field of ["data", "error", "ok", "warnings"]) {
    if (!hasOwn(value, field))
      throw new Error(`missing required field: ${field}`);
  }

  const protocolVersion = requireString(value, "protocolVersion");
  if (!/^\d+\.\d+$/.test(protocolVersion)) {
    throw new Error("protocolVersion must use MAJOR.MINOR format");
  }

  if (typeof value.ok !== "boolean") throw new Error("ok must be a boolean");
  if (!Array.isArray(value.warnings))
    throw new Error("warnings must be an array");

  const warnings = value.warnings.map(parseWarning);
  const error = value.error === null ? null : parseError(value.error);
  if (value.ok && (value.data === null || error !== null)) {
    throw new Error("successful result must have data and no error");
  }
  if (!value.ok && (value.data !== null || error === null)) {
    throw new Error("failed result must have null data and an error");
  }

  return {
    protocolVersion,
    tool: requireString(value, "tool"),
    toolVersion: requireString(value, "toolVersion"),
    requestId: requireString(value, "requestId"),
    ok: value.ok,
    data: value.data,
    warnings,
    error,
  };
}

export function requireCompatibleProtocol(version: string): void {
  const [major] = version.split(".");
  if (major !== "1")
    throw new Error(`unsupported protocol version: ${version}`);
}

export function parseCapabilities(value: unknown): ToolProtocolResult {
  const result = parseToolProtocolResult(value);
  if (!result.ok || !isObject(result.data)) {
    throw new Error("capabilities must be a successful result");
  }

  const data = result.data;
  const protocolVersion = requireString(data, "protocolVersion");
  const tool = requireString(data, "tool");
  const toolVersion = requireString(data, "toolVersion");
  if (
    protocolVersion !== result.protocolVersion ||
    tool !== result.tool ||
    toolVersion !== result.toolVersion
  ) {
    throw new Error("capability metadata must match its envelope");
  }
  if (
    !Array.isArray(data.dependencies) ||
    !data.dependencies.every((item) => typeof item === "string")
  ) {
    throw new Error("capability dependencies must be strings");
  }
  if (!Array.isArray(data.commands))
    throw new Error("commands must be an array");

  for (const command of data.commands) {
    if (!isObject(command)) throw new Error("command must be an object");
    requireString(command, "name");
    for (const field of [
      "readOnly",
      "supportsDryRun",
      "supportsStream",
      "supportsCancel",
    ]) {
      if (typeof command[field] !== "boolean")
        throw new Error(`${field} must be a boolean`);
    }
    if (!isObject(command.argumentsSchema)) {
      throw new Error("argumentsSchema must be an object");
    }
  }

  return result;
}

function validateEventFields(event: ProtocolEvent): void {
  switch (event.type) {
    case "started":
      requireString(event, "operation");
      break;
    case "progress":
      if (typeof event.current !== "number")
        throw new Error("progress.current must be a number");
      if (
        event.total !== null &&
        event.total !== undefined &&
        typeof event.total !== "number"
      ) {
        throw new Error("progress.total must be a number or null");
      }
      requireString(event, "message");
      break;
    case "warning":
      parseWarning(event);
      break;
    case "log":
      requireString(event, "level");
      requireString(event, "message");
      break;
    case "waiting_confirmation":
      requireString(event, "promptCode");
      requireString(event, "message");
      break;
    case "completed":
      if (event.ok !== true || !hasOwn(event, "result"))
        throw new Error("invalid completed event");
      break;
    case "failed":
      if (event.ok !== false) throw new Error("invalid failed event");
      parseError(event.error);
      break;
    case "cancelled":
      requireString(event, "message");
      break;
    default:
      // Unknown event types are forward-compatible extensions, but never terminal.
      break;
  }
}

export function parseEventStream(source: string): ProtocolEvent[] {
  const lines = source.split(/\r?\n/).filter((line) => line.trim() !== "");
  const events = lines.map((line, index) => {
    let value: unknown;
    try {
      value = JSON.parse(line);
    } catch {
      throw new Error(`line ${index + 1} is not valid JSON`);
    }
    if (!isObject(value))
      throw new Error(`line ${index + 1} must be an object`);

    const type = requireString(value, "type");
    const requestId = requireString(value, "requestId");
    if (!Number.isInteger(value.sequence) || value.sequence !== index) {
      throw new Error(`line ${index + 1} has an invalid sequence`);
    }

    const event: ProtocolEvent = {
      ...value,
      type,
      requestId,
      sequence: value.sequence as number,
    };
    validateEventFields(event);
    return event;
  });

  if (events.length === 0 || !terminalEventTypes.has(events.at(-1)!.type)) {
    throw new Error("event stream must end with a terminal event");
  }
  if (events.slice(0, -1).some((event) => terminalEventTypes.has(event.type))) {
    throw new Error("terminal event must be last");
  }
  return events;
}
