import { useQuery } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { ErrorState, LoadingState } from "../../app/components/AsyncStates";
import type { SnapshotRecord, VvCatalogDiagnosis } from "./types";

export function archiveStatus(record: SnapshotRecord) {
  switch (record.storeState) {
    case "available":
      return record.integrity === "not_checked"
        ? "ZIP present — not verified"
        : "Available";
    case "missing":
      return "ZIP missing";
    case "unavailable":
      return "ZIP unavailable — not an accessible ordinary file";
    case "invalid_reference":
      return "Invalid ZIP reference in index";
    case "offline":
      return "Storage offline";
    case "read_only":
      return "Read-only storage";
  }
}

function description(diagnosis: VvCatalogDiagnosis) {
  switch (diagnosis.state) {
    case "not_initialized":
      return "No VV project identity was found. This is not evidence that an external backup is missing.";
    case "configuration_error":
      return `VV metadata or location could not be resolved. ${diagnosis.message}`;
    case "store_missing":
      return "The configured VV archive folder was not found. Check the location or whether the drive is mounted.";
    case "store_unavailable":
      return "The configured VV archive folder is unavailable or is not an ordinary directory.";
    case "index_missing":
      return "Archive index missing. ZIPs may still exist; Hub does not scan or rebuild the index.";
    case "index_unavailable":
      return "The archive index is unavailable or is not an ordinary file.";
    case "index_invalid":
      return `Archive index could not be read. ${diagnosis.message}`;
    case "ready":
      return "Archive index is readable. Counts are based on index entries, not a ZIP scan.";
  }
}

export function VvCatalogStatus({
  projectId,
  onRefresh,
}: {
  projectId: string;
  onRefresh: () => void;
}) {
  const query = useQuery({
    queryKey: ["vv-catalog-diagnosis", projectId],
    queryFn: () => ipc.snapshots.diagnose(projectId).then(unwrapResult),
  });
  return (
    <section
      className="profile-section"
      aria-label="VibeVersion archive diagnostics"
    >
      <h2>VibeVersion archive diagnostics</h2>
      <p>
        Read-only: no ZIP extraction, content verification, or cloud upload
        check.
      </p>
      {query.isPending && <LoadingState />}
      {query.isError && (
        <ErrorState error={query.error} onRetry={() => void query.refetch()} />
      )}
      {query.data && (
        <>
          <p>{description(query.data)}</p>
          {query.data.state === "index_missing" && (
            <p>
              After checking the archive location, use{" "}
              <code>vv list --rescan</code> explicitly in the project CLI if you
              want to rebuild it.
            </p>
          )}
          {query.data.state === "ready" && (
            <ul>
              <li>ZIPs present, not verified: {query.data.present}</li>
              <li>ZIPs missing: {query.data.missing}</li>
              <li>ZIPs unavailable: {query.data.unavailable}</li>
              <li>Invalid ZIP references: {query.data.invalid_reference}</li>
            </ul>
          )}
          <button
            type="button"
            disabled={query.isFetching}
            onClick={() => {
              void query.refetch();
              onRefresh();
            }}
          >
            Refresh archive diagnosis
          </button>
        </>
      )}
    </section>
  );
}
