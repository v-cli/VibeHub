import { useI18n } from "../../lib/i18n/I18nProvider";
import type {
  ToolArgumentField,
  ToolArgumentValue,
  ToolCommandSpec,
} from "../../lib/ipc/types";
import type { ToolFormErrors, ToolFormValues } from "./schema";

export function SchemaForm({
  command,
  values,
  errors,
  disabled,
  onChange,
}: {
  command: ToolCommandSpec;
  values: ToolFormValues;
  errors: ToolFormErrors;
  disabled?: boolean;
  onChange: (field: ToolArgumentField, value: ToolArgumentValue) => void;
}) {
  const { t } = useI18n();
  return (
    <div className="schema-form">
      {command.arguments.map((field) => (
        <label className="schema-field" key={field.id}>
          <span>
            <b>{field.label}</b>
            {field.required && <em>{t("ui.required")}</em>}
            {field.sensitive && <em>{t("ui.sensitive")}</em>}
          </span>
          {renderInput(t, field, values[field.id], disabled, (value) =>
            onChange(field, value),
          )}
          {field.description && <small>{field.description}</small>}
          {errors[field.id] && (
            <code className="field-error">{errors[field.id]}</code>
          )}
        </label>
      ))}
    </div>
  );
}

function renderInput(
  t: import("../../lib/i18n/messages").Translate,
  field: ToolArgumentField,
  value: ToolArgumentValue,
  disabled: boolean | undefined,
  onChange: (value: ToolArgumentValue) => void,
) {
  if (field.type === "boolean") {
    return (
      <input
        type="checkbox"
        checked={Boolean(value)}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
    );
  }
  if (
    field.type === "enum" ||
    field.type === "project" ||
    field.type === "identity"
  ) {
    return (
      <select
        value={String(value ?? "")}
        disabled={disabled}
        onChange={(event) => onChange(event.target.value)}
      >
        <option value="">{t("ui.select")}</option>
        {field.options?.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    );
  }
  return (
    <input
      type={
        field.type === "number"
          ? "number"
          : field.sensitive
            ? "password"
            : "text"
      }
      value={typeof value === "boolean" ? "" : (value ?? "")}
      min={field.minimum}
      max={field.maximum}
      autoComplete={field.sensitive ? "new-password" : "off"}
      disabled={disabled}
      placeholder={field.placeholder}
      onChange={(event) =>
        onChange(
          field.type === "number"
            ? event.target.valueAsNumber
            : event.target.value,
        )
      }
    />
  );
}
