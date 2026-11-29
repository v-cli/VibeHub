import { useQuery } from "@tanstack/react-query";
import { useLocation } from "@tanstack/react-router";
import { useEffect, useMemo, useState } from "react";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";

const storageKey = "vibegui:selected-pair";

export function rememberSyncPair(id: string) {
  for (const storage of [sessionStorage, localStorage]) {
    if (id) storage.setItem(storageKey, id);
    else storage.removeItem(storageKey);
  }
}

/** An explicit URL reference never silently falls back to a different pair. */
export function resolveSyncPairId(search: string) {
  return (
    new URLSearchParams(search).get("pairId") ??
    sessionStorage.getItem(storageKey) ??
    localStorage.getItem(storageKey) ??
    ""
  );
}

export function useSyncContext() {
  const location = useLocation();
  const [selection, setSelection] = useState<{ href: string; id: string }>();
  const restoredId = useMemo(
    () => resolveSyncPairId(location.searchStr),
    [location.href, location.searchStr],
  );
  const requestedId =
    selection?.href === location.href ? selection.id : restoredId;
  const pairs = useQuery({
    queryKey: queryKeys.pairs.list(),
    queryFn: () => ipc.pairs.list().then(unwrapResult),
  });
  const pair = pairs.isSuccess
    ? pairs.data.find((item) => item.id === requestedId)
    : undefined;
  const invalid = pairs.isSuccess && Boolean(requestedId) && !pair;
  useEffect(() => {
    if (pair) rememberSyncPair(pair.id);
    else if (invalid) {
      // Only clear the invalid reference, not a newer selection from another view.
      for (const storage of [sessionStorage, localStorage]) {
        if (storage.getItem(storageKey) === requestedId)
          storage.removeItem(storageKey);
      }
    }
  }, [pair, invalid, requestedId]);
  return {
    pairs,
    pair,
    invalid,
    pairId: pair?.id ?? "",
    selectPair: (id: string) => {
      setSelection({ href: location.href, id });
      if (!id || pairs.data?.some((item) => item.id === id))
        rememberSyncPair(id);
    },
  };
}
