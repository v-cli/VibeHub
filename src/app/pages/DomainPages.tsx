import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import type {
  GitIdentity,
  Project,
  WorkspaceRoot,
} from "../../types/contracts";
import { Page } from "./DashboardPage";
import {
  DataTable,
  Dialog,
  Drawer,
  Paginator,
  PathDisplay,
  ProjectKindBadge,
  RiskConfirmation,
  SearchField,
  StatusTag,
  Toast,
  VirtualListBoundary,
  WorkspaceTypeBadge,
} from "../components/Primitives";

const workspaces: WorkspaceRoot[] = [
  {
    id: "ws-private",
    name: "Private DevOps",
    type: "private",
    path: "/Users/demo/Documents/_DevOps_",
    platform: "macos",
    scanDepth: 4,
    followSymlinks: false,
    excludePatterns: ["node_modules"],
    enabled: true,
    lastScannedAt: 1787402400000,
  },
  {
    id: "ws-llm",
    name: "GitOps · llm",
    type: "git",
    path: "/Users/demo/Documents/_GitOps_llm_",
    platform: "macos",
    scanDepth: 3,
    followSymlinks: false,
    excludePatterns: [],
    enabled: true,
    lastScannedAt: 1787402280000,
  },
  {
    id: "ws-next",
    name: "GitOps · next",
    type: "git",
    path: "/Users/demo/Documents/_GitOps_next_",
    platform: "macos",
    scanDepth: 3,
    followSymlinks: false,
    excludePatterns: [],
    enabled: true,
    lastScannedAt: 1787398800000,
  },
  {
    id: "ws-snapshot",
    name: "VibeVersion Archive",
    type: "snapshot",
    path: "/Volumes/VibeArchive/SnapshotStore",
    platform: "macos",
    scanDepth: 2,
    followSymlinks: false,
    excludePatterns: [],
    enabled: true,
    lastScannedAt: 1787395200000,
  },
];

const projects: Project[] = [
  {
    id: "p1",
    workspaceRootId: "ws-private",
    name: "VibeHub",
    path: "/Users/demo/Documents/_DevOps_/v-cli/VibeHub",
    kind: "vv",
    labels: ["desktop", "core"],
    favorite: true,
    hidden: false,
    lastModifiedAt: "2026-08-22T09:42:00Z",
    lastIndexedAt: "2026-08-22T09:45:00Z",
  },
  {
    id: "p2",
    workspaceRootId: "ws-llm",
    name: "VibeHub",
    path: "/Users/demo/Documents/_GitOps_llm_/v-cli/VibeHub",
    kind: "git_and_vv",
    labels: ["public"],
    favorite: true,
    hidden: false,
    lastModifiedAt: "2026-08-22T09:20:00Z",
    lastIndexedAt: "2026-08-22T09:45:00Z",
  },
  {
    id: "p3",
    workspaceRootId: "ws-next",
    name: "VibeRemote",
    path: "/Users/demo/Documents/_GitOps_next_/v-cli/VibeRemote-cross-platform-example-with-a-very-long-project-name",
    kind: "git",
    labels: ["remote", "Unicode-test-project"],
    favorite: false,
    hidden: false,
    lastModifiedAt: "2026-08-21T18:20:00Z",
    lastIndexedAt: "2026-08-22T09:40:00Z",
  },
];

const identities: GitIdentity[] = [
  {
    id: "id-llm",
    name: "GitHub · llm",
    provider: "GitHub",
    host: "github.com",
    username: "llm-labs",
    email: "dev@example.invalid",
    authMethod: "ssh",
    credentialReference: null,
    sshHostAlias: "github-llm",
    commitAuthorName: "llmist",
    commitAuthorEmail: "133128126+LLMist@users.noreply.github.com",
    signingMethod: "none",
    signingKeyReference: null,
    createdAt: "2026-08-20T00:00:00Z",
    updatedAt: "2026-08-20T00:00:00Z",
  },
  {
    id: "id-next",
    name: "GitHub · next",
    provider: "GitHub",
    host: "github.com",
    username: "next-studio",
    email: "release@example.invalid",
    authMethod: "https_helper",
    credentialReference: "keyring:github-next",
    sshHostAlias: null,
    commitAuthorName: "next",
    commitAuthorEmail: "release@example.invalid",
    signingMethod: "none",
    signingKeyReference: null,
    createdAt: "2026-08-20T00:00:00Z",
    updatedAt: "2026-08-20T00:00:00Z",
  },
];

function Toolbar({
  search,
  setSearch,
  children,
}: {
  search: string;
  setSearch: (value: string) => void;
  children?: React.ReactNode;
}) {
  const { t } = useI18n();
  return (
    <div className="page-toolbar">
      <SearchField value={search} onChange={setSearch} label={t("search")} />
      <div className="toolbar-actions">{children}</div>
    </div>
  );
}

export function WorkspacesPage() {
  const { t, locale } = useI18n();
  const [search, setSearch] = useState("");
  const filtered = workspaces.filter((item) =>
    `${item.name} ${item.path}`.toLowerCase().includes(search.toLowerCase()),
  );
  return (
    <Page title={t("workspaces")} intro={t("workspacesIntro")}>
      <Toolbar search={search} setSearch={setSearch}>
        <button className="primary-button" type="button">
          + {t("addWorkspace")}
        </button>
      </Toolbar>
      <DataTable
        rows={filtered}
        rowKey={(row) => row.id}
        empty={t("noWorkspaces")}
        columns={[
          {
            key: "name",
            header: t("name"),
            render: (row) => (
              <div className="cell-title">
                <b>{row.name}</b>
                <WorkspaceTypeBadge type={row.type} />
              </div>
            ),
          },
          {
            key: "path",
            header: t("path"),
            render: (row) => <PathDisplay path={row.path} />,
          },
          {
            key: "scan",
            header: t("scanStatus"),
            render: (row) => (
              <>
                <StatusTag tone={row.enabled ? "safe" : "neutral"}>
                  {row.enabled ? t("enabled") : t("disabled")}
                </StatusTag>
                <small className="cell-note">
                  {row.lastScannedAt
                    ? new Date(row.lastScannedAt).toLocaleString(locale)
                    : "—"}
                </small>
              </>
            ),
          },
        ]}
      />
    </Page>
  );
}

export function ProjectsPage() {
  const { t } = useI18n();
  const [search, setSearch] = useState("");
  const [page, setPage] = useState(1);
  const filtered = projects.filter((item) =>
    `${item.name} ${item.path} ${item.labels.join(" ")}`
      .toLowerCase()
      .includes(search.toLowerCase()),
  );
  return (
    <Page title={t("projects")} intro={t("projectsIntro")}>
      <Toolbar search={search} setSearch={setSearch}>
        <select aria-label={t("projectKind")}>
          <option>{t("filterAll")}</option>
          <option>{t("git")}</option>
          <option>{t("vv")}</option>
        </select>
      </Toolbar>
      <DataTable
        rows={filtered}
        rowKey={(row) => row.id}
        empty={t("noProjects")}
        columns={[
          {
            key: "name",
            header: t("project"),
            render: (row) => (
              <div className="cell-title">
                <b>
                  {row.favorite ? "★ " : ""}
                  {row.name}
                </b>
                <ProjectKindBadge kind={row.kind} />
                <span className="label-row">
                  {row.labels.map((label) => (
                    <small key={label}>{label}</small>
                  ))}
                </span>
              </div>
            ),
          },
          {
            key: "path",
            header: t("path"),
            render: (row) => <PathDisplay path={row.path} />,
          },
          {
            key: "status",
            header: t("status"),
            render: () => <StatusTag tone="safe">{t("indexed")}</StatusTag>,
          },
        ]}
      />
      <Paginator page={page} pages={3} onChange={setPage} />
    </Page>
  );
}

const diffRows = [
  {
    path: "src/app/router/router.tsx",
    kind: "Modified",
    tone: "attention" as const,
    rule: "include:**/*",
  },
  {
    path: "docs/architecture.md",
    kind: "Added",
    tone: "safe" as const,
    rule: "include:docs/**",
  },
  {
    path: ".env.production",
    kind: "Sensitive",
    tone: "danger" as const,
    rule: "secret:.env.*",
  },
  {
    path: "src/config/local.ts",
    kind: "Conflict",
    tone: "danger" as const,
    rule: "both-modified",
  },
  {
    path: "node_modules/cache.bin",
    kind: "Ignored",
    tone: "neutral" as const,
    rule: "exclude:node_modules",
  },
];

export function PairsPage() {
  const { t } = useI18n();
  const [search, setSearch] = useState("");
  const [open, setOpen] = useState(false);
  const rows = diffRows.filter((row) =>
    row.path.toLowerCase().includes(search.toLowerCase()),
  );
  return (
    <Page
      title={t("pairsSync")}
      intro={t("pairsIntro")}
      tools={
        <>
          <div className="section-heading">
            <h2>{t("diffPreview")}</h2>
            <div className="toolbar-actions">
              <Link className="secondary-button" to="/sync-preview">
                {t("openFullPreview")}
              </Link>
              <button
                className="primary-button"
                type="button"
                onClick={() => setOpen(true)}
              >
                {t("reviewImpact")}
              </button>
            </div>
          </div>
          <Toolbar search={search} setSearch={setSearch} />
        </>
      }
    >
      <div className="pair-map">
        <section>
          <WorkspaceTypeBadge type="private" />
          <h2>VibeHub · Private</h2>
          <PathDisplay path={projects[0].path} />
        </section>
        <span aria-hidden="true">→</span>
        <section>
          <WorkspaceTypeBadge type="git" />
          <h2>VibeHub · llm</h2>
          <PathDisplay path={projects[1].path} />
        </section>
      </div>
      <div className="file-tree" role="tree" aria-label={t("diffPreview")}>
        {rows.map((row) => (
          <div
            key={row.path}
            role="treeitem"
            className={`diff-row diff-${row.tone}`}
          >
            <span aria-hidden="true">
              {row.kind === "Sensitive"
                ? "⚠"
                : row.kind === "Conflict"
                  ? "◇"
                  : "·"}
            </span>
            <code>{row.path}</code>
            <StatusTag tone={row.tone}>
              {t(
                row.kind.toLowerCase() as
                  "modified" | "added" | "sensitive" | "conflict" | "ignored",
              )}
            </StatusTag>
            <small>{row.rule}</small>
          </div>
        ))}
      </div>
      <Dialog
        open={open}
        title={t("operationImpact")}
        onClose={() => setOpen(false)}
      >
        <RiskConfirmation
          plan={{
            riskLevel: "high",
            title: t("publishPrivateToGit"),
            impact: {
              summary: t("sensitiveImpactSummary"),
              affectedPaths: diffRows.map((row) => row.path),
              createCount: 1,
              modifyCount: 1,
              deleteCount: 0,
              reversible: true,
            },
            confirmationText: "PUBLISH",
          }}
          identity={identities[0]}
          onCancel={() => setOpen(false)}
          onConfirm={() => setOpen(false)}
        />
      </Dialog>
    </Page>
  );
}

export function SnapshotsPage() {
  const { t } = useI18n();
  const [drawer, setDrawer] = useState(false);
  const [toast, setToast] = useState(false);
  const snapshots = Array.from({ length: 120 }, (_, index) => ({
    id: `snap-${index}`,
    label:
      index === 0 ? "Before public sync" : `Automatic snapshot #${120 - index}`,
    date: new Date(1787400000000 - index * 3600000).toISOString(),
    size: `${(42.8 + index / 10).toFixed(1)} MB`,
  }));
  return (
    <Page title={t("snapshots")} intro={t("snapshotsIntro")}>
      <div className="summary-cards">
        <article>
          <span>{t("snapshots")}</span>
          <b>120</b>
        </article>
        <article>
          <span>{t("storageUsed")}</span>
          <b>5.4 GB</b>
        </article>
        <article>
          <span>{t("latestSnapshot")}</span>
          <b>09:20</b>
        </article>
      </div>
      <VirtualListBoundary
        items={snapshots}
        renderItem={(snapshot) => (
          <button
            className="snapshot-row"
            type="button"
            onClick={() => setDrawer(true)}
          >
            <span aria-hidden="true">◫</span>
            <b>{snapshot.label}</b>
            <time>{snapshot.date}</time>
            <small>{snapshot.size}</small>
          </button>
        )}
      />
      <Drawer
        open={drawer}
        title={t("restoreSnapshot")}
        onClose={() => setDrawer(false)}
      >
        <RiskConfirmation
          plan={{
            riskLevel: "critical",
            title: t("restoreSnapshot"),
            impact: {
              summary: t("restoreImpactSummary"),
              affectedPaths: ["src/app", "docs/architecture.md"],
              createCount: 3,
              modifyCount: 18,
              deleteCount: 2,
              reversible: true,
            },
            confirmationText: "RESTORE",
          }}
          onCancel={() => setDrawer(false)}
          onConfirm={() => {
            setDrawer(false);
            setToast(true);
          }}
        />
      </Drawer>
      {toast && (
        <Toast message={t("restoreQueued")} onDismiss={() => setToast(false)} />
      )}
    </Page>
  );
}
