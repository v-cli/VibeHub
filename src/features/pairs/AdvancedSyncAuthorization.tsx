import { useEffect, useState } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { StatusTag } from "../../app/components/Primitives";

type Props = {
  direction: "private_to_git" | "bidirectional";
  onDirectionChange: (value: "private_to_git" | "bidirectional") => void;
  onAuthorizationChange: (authorized: boolean) => void;
};

export function AdvancedSyncAuthorization({
  direction,
  onDirectionChange,
  onAuthorizationChange,
}: Props) {
  const { t } = useI18n();
  const [advanced, setAdvanced] = useState(direction === "bidirectional");
  const [deletes, setDeletes] = useState(false);
  const [mirror, setMirror] = useState(false);
  const [typed, setTyped] = useState("");
  const highestRisk = deletes || mirror;
  const authorized =
    (direction === "private_to_git" || advanced) &&
    (!highestRisk || typed === "ENABLE DESTRUCTIVE SYNC");
  useEffect(() => {
    onAuthorizationChange(authorized);
  }, [authorized, onAuthorizationChange]);
  return (
    <section className="baseline-warning advanced-sync-authorization">
      <b>{t("AdvancedSyncAuthorization.advancedSyncAuthorization")}</b>
      <label className="check-row">
        <input
          type="checkbox"
          checked={advanced}
          onChange={(event) => {
            const next = event.target.checked;
            setAdvanced(next);
            if (!next) {
              setDeletes(false);
              setMirror(false);
              setTyped("");
              onDirectionChange("private_to_git");
            }
          }}
        />
        {t("AdvancedSyncAuthorization.explicitlyEnableAdvancedMode")}
      </label>
      <label className="check-row">
        <input
          type="checkbox"
          disabled={!advanced}
          checked={direction === "bidirectional"}
          onChange={(event) =>
            onDirectionChange(
              event.target.checked ? "bidirectional" : "private_to_git",
            )
          }
        />
        {t(
          "AdvancedSyncAuthorization.bidirectionalSyncPerConflictResolutionRequired",
        )}
      </label>
      <label className="check-row">
        <input
          type="checkbox"
          disabled={!advanced}
          checked={deletes}
          onChange={(event) => {
            setDeletes(event.target.checked);
            if (!event.target.checked) setMirror(false);
          }}
        />
        {t("AdvancedSyncAuthorization.propagateDeletesConfirmEveryRun")}
      </label>
      <label className="check-row">
        <input
          type="checkbox"
          disabled={!advanced || !deletes}
          checked={mirror}
          onChange={(event) => setMirror(event.target.checked)}
        />
        Mirror
      </label>
      {highestRisk && (
        <label>
          {t(
            "AdvancedSyncAuthorization.typeENABLEDESTRUCTIVESYNCToAuthorizeHighestRiskOptions",
          )}
          <input
            value={typed}
            onChange={(event) => setTyped(event.target.value)}
          />
        </label>
      )}
      <StatusTag tone={authorized ? "attention" : "danger"}>
        {authorized
          ? t(
              "AdvancedSyncAuthorization.authorizationIsBoundOnlyToTheseSettings",
            )
          : t("AdvancedSyncAuthorization.notAuthorized")}
      </StatusTag>
      <small>
        {t(
          "AdvancedSyncAuthorization.savingThePairDoesNotExecuteSyncPlanToken",
        )}
      </small>
    </section>
  );
}
