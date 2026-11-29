import type {
  ToolArgumentField,
  ToolArgumentValue,
  ToolCommandSpec,
} from "../../lib/ipc/types";

export type ToolFormValues = Record<string, ToolArgumentValue>;
export type ToolFormErrors = Record<string, string>;

export function defaultValues(command: ToolCommandSpec): ToolFormValues {
  return Object.fromEntries(
    command.arguments.map((field) => [
      field.id,
      field.defaultValue ?? emptyValue(field),
    ]),
  );
}

function emptyValue(field: ToolArgumentField): ToolArgumentValue {
  if (field.type === "boolean") return false;
  if (field.type === "number") return field.minimum ?? 0;
  return "";
}

export function validateToolArguments(
  command: ToolCommandSpec,
  values: ToolFormValues,
): ToolFormErrors {
  const errors: ToolFormErrors = {};
  const known = new Set(command.arguments.map((field) => field.id));
  for (const key of Object.keys(values)) {
    if (!known.has(key)) errors[key] = "UNKNOWN_FIELD";
  }
  for (const field of command.arguments) {
    const value = values[field.id];
    if (
      field.required &&
      (value === "" || value === null || value === undefined)
    ) {
      errors[field.id] = "REQUIRED";
      continue;
    }
    if (value === "" || value === null || value === undefined) continue;
    if (field.type === "number") {
      if (typeof value !== "number" || !Number.isFinite(value))
        errors[field.id] = "INVALID_NUMBER";
      else if (field.minimum !== undefined && value < field.minimum)
        errors[field.id] = "BELOW_MINIMUM";
      else if (field.maximum !== undefined && value > field.maximum)
        errors[field.id] = "ABOVE_MAXIMUM";
    } else if (field.type === "boolean") {
      if (typeof value !== "boolean") errors[field.id] = "INVALID_BOOLEAN";
    } else if (typeof value !== "string") {
      errors[field.id] = "INVALID_STRING";
    } else if (
      field.options &&
      !field.options.some((option) => option.value === value)
    ) {
      errors[field.id] = "INVALID_ENUM";
    } else if (field.pattern && !new RegExp(field.pattern).test(value)) {
      errors[field.id] = "PATTERN_MISMATCH";
    }
  }
  return errors;
}

export function redactToolArguments(
  command: ToolCommandSpec,
  values: ToolFormValues,
): Record<string, ToolArgumentValue | "[REDACTED]"> {
  return Object.fromEntries(
    command.arguments
      .filter(
        (field) => values[field.id] !== "" && values[field.id] !== undefined,
      )
      .map((field) => [
        field.id,
        field.sensitive ? "[REDACTED]" : values[field.id],
      ]),
  );
}

export function commandPreview(
  toolId: string,
  command: ToolCommandSpec,
  values: ToolFormValues,
  dryRun: boolean,
): string {
  const parts = [toolId, command.name];
  for (const field of command.arguments) {
    const value = values[field.id];
    if (value === "" || value === undefined || value === false) continue;
    parts.push(`--${field.id}`);
    if (value !== true)
      parts.push(field.sensitive ? "[REDACTED]" : quote(String(value)));
  }
  if (dryRun && command.supportsDryRun) parts.push("--dry-run");
  return parts.join(" ");
}

function quote(value: string): string {
  return /\s/.test(value) ? JSON.stringify(value) : value;
}
