import { createContext, useContext, useState, type ReactNode } from "react";
import type { AuthorValues } from "../../lib/ipc/author";

interface Template extends AuthorValues {
  id: string;
  label: string;
}
const Templates = createContext<{
  items: Template[];
  save: (entry: Omit<Template, "id">, id?: string) => void;
  remove: (id: string) => void;
} | null>(null);
export function AuthorTemplatesProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<Template[]>([]);
  return (
    <Templates.Provider
      value={{
        items,
        save(entry, id) {
          const next = { ...entry, id: id ?? crypto.randomUUID() };
          setItems((old) =>
            id
              ? old.map((item) => (item.id === id ? next : item))
              : old.length < 32
                ? [...old, next]
                : old,
          );
        },
        remove(id) {
          setItems((old) => old.filter((item) => item.id !== id));
        },
      }}
    >
      {children}
    </Templates.Provider>
  );
}
export function useTemplates() {
  const templates = useContext(Templates);
  if (!templates) throw new Error("Missing AuthorTemplatesProvider");
  return templates;
}
export function validAuthorFields(name: string, email: string) {
  const bytes = (value: string) => new TextEncoder().encode(value).length;
  return (
    !!name &&
    bytes(name) <= 256 &&
    !/[<>\p{Cc}]/u.test(name) &&
    bytes(email) <= 256 &&
    /^[^\s@<>\p{Cc}]+@[^\s@<>\p{Cc}]+$/u.test(email)
  );
}

export function AuthorTemplates() {
  const templates = useTemplates();
  const [filter, setFilter] = useState("");
  const [draft, setDraft] = useState<Omit<Template, "id">>();
  const [editing, setEditing] = useState<string>();
  const [removing, setRemoving] = useState<string>();
  const [notice, setNotice] = useState("");
  const rows = templates.items.filter((item) =>
    `${item.label} ${item.name} ${item.email}`
      .toLowerCase()
      .includes(filter.trim().toLowerCase()),
  );
  function close() {
    setEditing(undefined);
    setDraft(undefined);
  }
  return (
    <section aria-label="Git author templates">
      <h3>Git author templates</h3>
      <p>
        Templates are kept for this app session only. Choose a Pair in Desk to
        copy a template's values. Editing or removing a template does not change
        existing Pair authors.
      </p>
      <label className="relay-field">
        Filter templates{" "}
        <input value={filter} onChange={(e) => setFilter(e.target.value)} />
      </label>
      <button
        disabled={templates.items.length >= 32}
        onClick={() => {
          setEditing(undefined);
          setRemoving(undefined);
          setDraft({ label: "", name: "", email: "" });
        }}
      >
        Add author template
      </button>
      {!rows.length && <p>No matching author templates.</p>}
      <ul className="relay-list">
        {rows.map((entry) => (
          <li key={entry.id}>
            <strong>{entry.label}</strong>
            <p>
              {entry.name} &lt;{entry.email}&gt;
            </p>
            <div className="relay-row">
              <button
                onClick={() => {
                  setRemoving(undefined);
                  setEditing(entry.id);
                  setDraft({
                    label: entry.label,
                    name: entry.name,
                    email: entry.email,
                  });
                }}
              >
                Edit {entry.label}
              </button>
              <button
                onClick={() => {
                  close();
                  setRemoving(entry.id);
                }}
              >
                Remove {entry.label}
              </button>
            </div>
            {removing === entry.id && (
              <div>
                <p>
                  Remove only this template? Existing Pair authors are not
                  changed.
                </p>
                <button
                  onClick={() => {
                    templates.remove(entry.id);
                    setRemoving(undefined);
                    setNotice("Template removed; no Pair was changed.");
                  }}
                >
                  Remove template only
                </button>{" "}
                <button onClick={() => setRemoving(undefined)}>
                  Keep template
                </button>
              </div>
            )}
          </li>
        ))}
      </ul>
      {draft && (
        <form
          className="relay-panel"
          onSubmit={(e) => {
            e.preventDefault();
            const values = {
              label: draft.label.trim(),
              name: draft.name.trim(),
              email: draft.email.trim(),
            };
            if (!values.label || !validAuthorFields(values.name, values.email))
              return;
            templates.save(values, editing);
            close();
            setNotice("Template saved for this session; no Pair was changed.");
          }}
        >
          <label className="relay-field">
            Template label{" "}
            <input
              value={draft.label}
              maxLength={80}
              onChange={(e) => setDraft({ ...draft, label: e.target.value })}
            />
          </label>
          <label className="relay-field">
            Author name{" "}
            <input
              value={draft.name}
              maxLength={256}
              onChange={(e) => setDraft({ ...draft, name: e.target.value })}
            />
          </label>
          <label className="relay-field">
            Author email{" "}
            <input
              value={draft.email}
              maxLength={256}
              onChange={(e) => setDraft({ ...draft, email: e.target.value })}
            />
          </label>
          <button
            disabled={
              !draft.label.trim() ||
              !validAuthorFields(draft.name.trim(), draft.email.trim())
            }
          >
            Save author template
          </button>{" "}
          <button type="button" onClick={close}>
            Cancel template edit
          </button>
        </form>
      )}
      {notice && <p role="status">{notice}</p>}
    </section>
  );
}
