import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import type {
  GitIdentity,
  OperationImpact,
  ProjectKind,
  RiskLevel,
  WorkspaceRootType,
} from "../../types/contracts";

export function StatusTag({
  children,
  tone = "neutral",
}: {
  children: ReactNode;
  tone?: "safe" | "attention" | "danger" | "neutral" | "info";
}) {
  return <span className={`status-tag status-${tone}`}>{children}</span>;
}

export function PathDisplay({ path }: { path: string }) {
  const { t } = useI18n();
  const [copied, setCopied] = useState(false);
  async function copy() {
    await navigator.clipboard?.writeText(path);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1200);
  }
  return (
    <span className="path-display" title={path}>
      <code>{path}</code>
      <button
        type="button"
        onClick={() => void copy()}
        aria-label={t("copyPath")}
      >
        {copied ? "✓" : "⧉"}
      </button>
    </span>
  );
}

export function WorkspaceTypeBadge({ type }: { type: WorkspaceRootType }) {
  const { t } = useI18n();
  const labels = {
    private: t("privateWorkspace"),
    git: t("gitWorkspace"),
    snapshot: t("snapshotStore"),
    archive: t("archive"),
  };
  return (
    <StatusTag
      tone={
        type === "private" ? "attention" : type === "git" ? "info" : "neutral"
      }
    >
      {labels[type]}
    </StatusTag>
  );
}

export function ProjectKindBadge({ kind }: { kind: ProjectKind }) {
  const { t } = useI18n();
  return (
    <StatusTag tone={kind.includes("git") ? "info" : "neutral"}>
      {t(kind)}
    </StatusTag>
  );
}

export function IdentityBadge({
  identity,
}: {
  identity: Pick<GitIdentity, "name" | "provider" | "username">;
}) {
  return (
    <span className="identity-badge">
      <span aria-hidden="true">◉</span>
      <b>{identity.name}</b>
      <small>
        {identity.provider}
        {identity.username ? ` · ${identity.username}` : ""}
      </small>
    </span>
  );
}

export interface SearchableSelectOption {
  value: string;
  label: string;
  searchText?: string;
  leadingText?: string;
  trailingText?: string;
}

function SearchableSelectOptionContent({
  option,
}: {
  option: SearchableSelectOption;
}) {
  if (option.leadingText !== undefined && option.trailingText !== undefined) {
    return (
      <span className="searchable-select-split" title={option.label}>
        <span className="searchable-select-leading">{option.leadingText}</span>
        <span className="searchable-select-trailing">
          {option.trailingText}
        </span>
      </span>
    );
  }
  return <span className="searchable-select-label">{option.label}</span>;
}

export function SearchableSelect({
  value,
  options,
  onChange,
  label,
  searchPlaceholder,
  emptyText,
  required = false,
}: {
  value: string;
  options: SearchableSelectOption[];
  onChange: (value: string) => void;
  label: string;
  searchPlaceholder: string;
  emptyText: string;
  required?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [highlighted, setHighlighted] = useState(0);
  const rootRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const selected = options.find((option) => option.value === value);
  const filteredOptions = useMemo(() => {
    const normalized = query.trim().toLocaleLowerCase();
    if (!normalized) return options;
    return options.filter((option) =>
      (option.searchText ?? option.label)
        .toLocaleLowerCase()
        .includes(normalized),
    );
  }, [options, query]);

  useEffect(() => {
    if (!open) return;
    setHighlighted(0);
    searchRef.current?.focus();
    const closeOnOutsideClick = (event: MouseEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", closeOnOutsideClick);
    return () => document.removeEventListener("mousedown", closeOnOutsideClick);
  }, [open]);

  function choose(nextValue: string) {
    onChange(nextValue);
    setOpen(false);
    setQuery("");
  }

  return (
    <div className="searchable-select" ref={rootRef}>
      <button
        type="button"
        className="searchable-select-trigger"
        role="combobox"
        aria-label={label}
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-required={required}
        onClick={() => {
          setQuery("");
          setOpen((current) => !current);
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "Enter") {
            event.preventDefault();
            setQuery("");
            setOpen(true);
          }
        }}
      >
        {selected ? (
          <SearchableSelectOptionContent option={selected} />
        ) : (
          <span className="searchable-select-label">—</span>
        )}
        <span className="searchable-select-chevron" aria-hidden="true">
          ⌄
        </span>
      </button>
      {open && (
        <div className="searchable-select-menu">
          <input
            ref={searchRef}
            type="search"
            value={query}
            aria-label={searchPlaceholder}
            placeholder={searchPlaceholder}
            onChange={(event) => {
              setQuery(event.target.value);
              setHighlighted(0);
            }}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                setOpen(false);
              } else if (event.key === "ArrowDown") {
                event.preventDefault();
                setHighlighted((current) =>
                  Math.min(current + 1, filteredOptions.length - 1),
                );
              } else if (event.key === "ArrowUp") {
                event.preventDefault();
                setHighlighted((current) => Math.max(current - 1, 0));
              } else if (
                event.key === "Enter" &&
                filteredOptions[highlighted]
              ) {
                event.preventDefault();
                choose(filteredOptions[highlighted].value);
              }
            }}
          />
          <div className="searchable-select-options" role="listbox">
            {filteredOptions.length ? (
              filteredOptions.map((option, index) => (
                <button
                  type="button"
                  role="option"
                  aria-selected={option.value === value}
                  className={index === highlighted ? "is-highlighted" : ""}
                  key={option.value}
                  onMouseEnter={() => setHighlighted(index)}
                  onClick={(event) => {
                    // Prevent the wrapping form label from re-activating the
                    // trigger after an option has closed the menu.
                    event.preventDefault();
                    event.stopPropagation();
                    choose(option.value);
                  }}
                >
                  <SearchableSelectOptionContent option={option} />
                  <span className="searchable-select-check" aria-hidden="true">
                    {option.value === value ? "✓" : ""}
                  </span>
                </button>
              ))
            ) : (
              <div className="searchable-select-empty">{emptyText}</div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

export function SearchField({
  value,
  onChange,
  label,
}: {
  value: string;
  onChange: (value: string) => void;
  label: string;
}) {
  return (
    <label className="search-field">
      <span aria-hidden="true">⌕</span>
      <span className="sr-only">{label}</span>
      <input
        type="search"
        value={value}
        placeholder={label}
        onChange={(event) => onChange(event.target.value)}
      />
    </label>
  );
}

export interface Column<T> {
  key: string;
  header: string;
  render: (item: T) => ReactNode;
}

export function DataTable<T>({
  rows,
  columns,
  rowKey,
  empty,
}: {
  rows: T[];
  columns: Column<T>[];
  rowKey: (row: T) => string;
  empty: string;
}) {
  if (!rows.length) return <EmptyState title={empty} />;
  return (
    <div className="table-scroll" role="region" tabIndex={0} aria-label={empty}>
      <table className="data-table">
        <thead>
          <tr>
            {columns.map((column) => (
              <th key={column.key} scope="col">
                {column.header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={rowKey(row)}>
              {columns.map((column) => (
                <td key={column.key}>{column.render(row)}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function Paginator({
  page,
  pages,
  onChange,
}: {
  page: number;
  pages: number;
  onChange: (page: number) => void;
}) {
  const { t } = useI18n();
  return (
    <nav className="pagination" aria-label={t("pagination")}>
      <button
        type="button"
        disabled={page <= 1}
        onClick={() => onChange(page - 1)}
      >
        ← {t("previous")}
      </button>
      <span>{t("pageOf", { page, pages })}</span>
      <button
        type="button"
        disabled={page >= pages}
        onClick={() => onChange(page + 1)}
      >
        {t("next")} →
      </button>
    </nav>
  );
}

export function VirtualListBoundary<T>({
  items,
  rowHeight = 58,
  height = 290,
  renderItem,
}: {
  items: T[];
  rowHeight?: number;
  height?: number;
  renderItem: (item: T, index: number) => ReactNode;
}) {
  const [scrollTop, setScrollTop] = useState(0);
  const overscan = 4;
  const start = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const visible = Math.ceil(height / rowHeight) + overscan * 2;
  const end = Math.min(items.length, start + visible);
  return (
    <div
      className="virtual-list"
      style={{ height }}
      onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}
    >
      <div style={{ height: items.length * rowHeight, position: "relative" }}>
        {items.slice(start, end).map((item, offset) => (
          <div
            key={start + offset}
            style={{
              position: "absolute",
              top: (start + offset) * rowHeight,
              height: rowHeight,
              left: 0,
              right: 0,
            }}
          >
            {renderItem(item, start + offset)}
          </div>
        ))}
      </div>
    </div>
  );
}

export function EmptyState({
  title,
  description,
  action,
}: {
  title: string;
  description?: string;
  action?: ReactNode;
}) {
  return (
    <div className="empty-state">
      <span aria-hidden="true">◇</span>
      <h3>{title}</h3>
      {description && <p>{description}</p>}
      {action}
    </div>
  );
}

export function Dialog({
  open,
  title,
  children,
  onClose,
  className = "",
}: {
  open: boolean;
  title: string;
  children: ReactNode;
  onClose: () => void;
  className?: string;
}) {
  const { t } = useI18n();
  const titleId = useId();
  const closeRef = useRef<HTMLButtonElement>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  useEffect(() => {
    if (!open) return;
    closeRef.current?.focus();
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") onCloseRef.current();
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [open]);
  if (!open) return null;
  return (
    <div
      className="overlay"
      role="presentation"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <section
        className={`dialog ${className}`.trim()}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
      >
        <header>
          <h2 id={titleId}>{title}</h2>
          <button
            ref={closeRef}
            type="button"
            onClick={onClose}
            aria-label={t("ui.close")}
          >
            ×
          </button>
        </header>
        {children}
      </section>
    </div>
  );
}

export function Drawer({
  open,
  title,
  children,
  onClose,
}: {
  open: boolean;
  title: string;
  children: ReactNode;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const titleId = useId();
  useEffect(() => {
    if (!open) return;
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [open, onClose]);
  if (!open) return null;
  return (
    <div className="drawer-layer">
      <button
        className="drawer-scrim"
        type="button"
        aria-label={t("ui.close")}
        onClick={onClose}
      />
      <aside
        className="drawer"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
      >
        <header>
          <h2 id={titleId}>{title}</h2>
          <button type="button" onClick={onClose} aria-label={t("ui.close")}>
            ×
          </button>
        </header>
        {children}
      </aside>
    </div>
  );
}

export function Toast({
  message,
  onDismiss,
}: {
  message: string;
  onDismiss: () => void;
}) {
  useEffect(() => {
    const timer = window.setTimeout(onDismiss, 2500);
    return () => window.clearTimeout(timer);
  }, [onDismiss]);
  return (
    <div className="toast" role="status">
      ✓ {message}
      <button type="button" onClick={onDismiss}>
        ×
      </button>
    </div>
  );
}

export function RiskConfirmation({
  plan,
  identity,
  onConfirm,
  onCancel,
}: {
  plan: {
    riskLevel: RiskLevel;
    title: string;
    impact: OperationImpact;
    confirmationText?: string | null;
  };
  identity?: Pick<GitIdentity, "name" | "provider" | "username">;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const { t } = useI18n();
  const [text, setText] = useState("");
  const valid = !plan.confirmationText || text === plan.confirmationText;
  const totals = useMemo(
    () =>
      plan.impact.createCount +
      plan.impact.modifyCount +
      plan.impact.deleteCount,
    [plan],
  );
  return (
    <div className="confirmation-plan">
      <StatusTag
        tone={
          plan.riskLevel === "critical" || plan.riskLevel === "high"
            ? "danger"
            : "attention"
        }
      >
        {t(plan.riskLevel)}
      </StatusTag>
      <h3>{plan.title}</h3>
      <p>{plan.impact.summary}</p>
      <div className="impact-grid">
        <span>+ {plan.impact.createCount}</span>
        <span>± {plan.impact.modifyCount}</span>
        <span>− {plan.impact.deleteCount}</span>
        <b>
          {totals} {t("files")}
        </b>
      </div>
      {identity && <IdentityBadge identity={identity} />}
      <StatusTag tone="info">{t("dryRunComplete")}</StatusTag>
      {plan.confirmationText && (
        <label className="form-field">
          {t("typeToConfirm", { text: plan.confirmationText })}
          <input
            value={text}
            onChange={(event) => setText(event.target.value)}
          />
        </label>
      )}
      <div className="dialog-actions">
        <button className="secondary-button" type="button" onClick={onCancel}>
          {t("cancel")}
        </button>
        <button
          className="danger-button"
          type="button"
          disabled={!valid}
          onClick={onConfirm}
        >
          {t("confirmOperation")}
        </button>
      </div>
    </div>
  );
}
