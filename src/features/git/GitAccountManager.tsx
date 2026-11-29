import { listen } from "@tauri-apps/api/event";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Dialog, StatusTag } from "../../app/components/Primitives";
import { ipc } from "../../lib/ipc";
import { useI18n } from "../../lib/i18n/I18nProvider";
import type { GitIdentity, GitIdentityInput } from "../../types/contracts";

const llmistDefaults: GitIdentityInput = {
  name: "GitHub · LLMist",
  provider: "GitHub",
  host: "github.com",
  username: "LLMist",
  email: "133128126+LLMist@users.noreply.github.com",
  authMethod: "https_helper",
  credentialReference: null,
  sshHostAlias: null,
  commitAuthorName: "llmist",
  commitAuthorEmail: "133128126+LLMist@users.noreply.github.com",
  signingMethod: "none",
  signingKeyReference: null,
};

function inputFrom(identity?: GitIdentity | null): GitIdentityInput {
  return identity
    ? {
        name: identity.name,
        provider: identity.provider,
        host: identity.host,
        username: identity.username,
        email: identity.email,
        authMethod: identity.authMethod,
        credentialReference: identity.credentialReference,
        sshHostAlias: identity.sshHostAlias,
        commitAuthorName: identity.commitAuthorName,
        commitAuthorEmail: identity.commitAuthorEmail,
        signingMethod: identity.signingMethod,
        signingKeyReference: identity.signingKeyReference,
      }
    : llmistDefaults;
}

export function GitAccountManager({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const client = useQueryClient();
  const identities = useQuery({
    queryKey: ["git-identities"],
    queryFn: async () => {
      const result = await ipc.pairs.listIdentities();
      if (!result.ok) throw result.error;
      return result.data;
    },
    enabled: open,
  });
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const selected =
    identities.data?.find((item) => item.id === selectedId) ?? null;
  const [form, setForm] = useState<GitIdentityInput>(llmistDefaults);
  const [message, setMessage] = useState("");
  const [deviceCode, setDeviceCode] = useState("");
  useEffect(() => {
    setForm(inputFrom(selected));
  }, [selected]);
  useEffect(() => {
    if (!open || !("__TAURI_INTERNALS__" in window)) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<string>("github-auth-device-code", (event) => {
      setDeviceCode(event.payload);
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [open]);

  const authorize = useMutation({
    mutationFn: async () => {
      setDeviceCode("");
      const result = await ipc.pairs.authorizeGitHub();
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: (result) => {
      setForm((value) => {
        const accountChanged =
          !!value.username &&
          value.username.toLowerCase() !== result.login.toLowerCase();
        return {
          ...value,
          name: accountChanged ? `GitHub · ${result.login}` : value.name,
          username: result.login,
          email: accountChanged ? null : value.email,
          authMethod: "https_helper",
          credentialReference: null,
          sshHostAlias: null,
          commitAuthorName: accountChanged ? null : value.commitAuthorName,
          commitAuthorEmail: accountChanged ? null : value.commitAuthorEmail,
        };
      });
      setMessage(result.message);
    },
  });
  const save = useMutation({
    mutationFn: async () => {
      const result = selectedId
        ? await ipc.pairs.updateIdentity(selectedId, form)
        : await ipc.pairs.createIdentity(form);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: async (identity) => {
      setSelectedId(identity.id);
      setMessage(t("GitAccountManager.accountConfigurationSaved"));
      await client.invalidateQueries({ queryKey: ["git-identities"] });
    },
  });
  const remove = useMutation({
    mutationFn: async () => {
      if (!selectedId) return false;
      const result = await ipc.pairs.removeIdentity(selectedId);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: async () => {
      setSelectedId(null);
      setForm(llmistDefaults);
      await client.invalidateQueries({ queryKey: ["git-identities"] });
    },
  });

  return (
    <Dialog
      open={open}
      title={t("GitAccountManager.gitAuthorizedAccounts")}
      onClose={onClose}
    >
      <div className="git-account-manager">
        <aside>
          <button
            type="button"
            className={!selectedId ? "active" : ""}
            onClick={() => {
              setSelectedId(null);
              setForm(llmistDefaults);
            }}
          >
            + {t("GitAccountManager.addAccount")}
          </button>
          {identities.data?.map((identity) => (
            <button
              type="button"
              className={selectedId === identity.id ? "active" : ""}
              key={identity.id}
              onClick={() => setSelectedId(identity.id)}
            >
              <b>{identity.name}</b>
              <small>{identity.username ?? identity.host}</small>
            </button>
          ))}
        </aside>
        <section>
          <div className="git-account-auth-row">
            <div>
              <h3>{t("GitAccountManager.browserAuthorization")}</h3>
              <p>
                {t(
                  "GitAccountManager.thisOpensGitHubSDeviceAuthorizationPageAndCopies",
                )}
              </p>
            </div>
            <button
              className="primary-button"
              type="button"
              disabled={authorize.isPending}
              onClick={() => authorize.mutate()}
            >
              {authorize.isPending
                ? t("GitAccountManager.browserOpenedCodeCopied")
                : t("GitAccountManager.signInAndAuthorizeGitHub")}
            </button>
          </div>
          {authorize.isPending && deviceCode && (
            <div className="git-device-code" role="status">
              <div>
                <small>{t("GitAccountManager.githubOneTimeCode")}</small>
                <strong>{deviceCode}</strong>
              </div>
              <button
                className="secondary-button"
                type="button"
                onClick={() => void navigator.clipboard?.writeText(deviceCode)}
              >
                {t("GitAccountManager.copyCode")}
              </button>
            </div>
          )}
          <label>
            {t("GitAccountManager.displayName")}
            <input
              value={form.name}
              onChange={(event) =>
                setForm({ ...form, name: event.target.value })
              }
            />
          </label>
          <label>
            {t("ui.githubLogin")}{" "}
            <input
              value={form.username ?? ""}
              onChange={(event) =>
                setForm({ ...form, username: event.target.value || null })
              }
            />
          </label>
          <label>
            {t("ui.commitAuthor")}{" "}
            <input
              value={form.commitAuthorName ?? ""}
              onChange={(event) =>
                setForm({
                  ...form,
                  commitAuthorName: event.target.value || null,
                })
              }
            />
          </label>
          <label>
            {t("ui.commitEmail")}{" "}
            <input
              value={form.commitAuthorEmail ?? ""}
              onChange={(event) =>
                setForm({
                  ...form,
                  commitAuthorEmail: event.target.value || null,
                  email: event.target.value || null,
                })
              }
            />
          </label>
          <label>
            {t("GitAccountManager.authenticationMethod")}
            <select
              value={form.authMethod}
              onChange={(event) =>
                setForm({
                  ...form,
                  authMethod: event.target
                    .value as GitIdentityInput["authMethod"],
                })
              }
            >
              <option value="https_helper">{t("ui.httpsBrowserHelper")}</option>
              <option value="ssh">{t("ui.sshHostAlias")}</option>
              <option value="token_reference">{t("ui.tokenReference")}</option>
            </select>
          </label>
          {form.authMethod === "ssh" && (
            <label>
              {t("ui.sshHostAlias")}{" "}
              <input
                value={form.sshHostAlias ?? ""}
                onChange={(event) =>
                  setForm({ ...form, sshHostAlias: event.target.value || null })
                }
              />
            </label>
          )}
          {(message || authorize.error || save.error || remove.error) && (
            <StatusTag
              tone={
                authorize.error || save.error || remove.error
                  ? "danger"
                  : "safe"
              }
            >
              {message || String(authorize.error || save.error || remove.error)}
            </StatusTag>
          )}
          <div className="dialog-actions">
            <button
              className="secondary-button"
              type="button"
              disabled={!selectedId || remove.isPending}
              onClick={() => remove.mutate()}
            >
              {t("GitAccountManager.delete")}
            </button>
            <button
              className="primary-button"
              type="button"
              disabled={
                !form.name.trim() ||
                !form.commitAuthorName?.trim() ||
                !form.commitAuthorEmail?.trim() ||
                save.isPending
              }
              onClick={() => save.mutate()}
            >
              {t("GitAccountManager.saveAccount")}
            </button>
          </div>
        </section>
      </div>
    </Dialog>
  );
}
