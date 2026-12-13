import { useCallback, useEffect, useRef } from "react";

export type WriteOutcome =
  "verified" | "not-applied" | "partial" | "unknown" | "awaiting-review";
export type ReviewedScope = { reviewedAt: number; description: string };
export type WriteAttempt = (
  scope: ReviewedScope,
) => ((outcome: WriteOutcome, evidence?: string) => void) | undefined;

/** Own one backend review token for the lifetime of a target-keyed panel.
 * The backend still enforces expiry, single use and reviewed inputs. */
export function useReviewApproval(discard: (id: string) => Promise<unknown>) {
  const state = useRef({
    mounted: false,
    generation: 0,
    id: null as string | null,
  });
  const dispose = useCallback(
    (id: string) => {
      void discard(id).catch(() => {
        /* An unreachable backend lets the ID expire. */
      });
    },
    [discard],
  );
  const cancel = useCallback(() => {
    const current = state.current;
    const id = current.id;
    current.id = null;
    current.generation++;
    if (id) dispose(id);
  }, [dispose]);

  useEffect(() => {
    state.current.mounted = true;
    return () => {
      state.current.mounted = false;
      cancel();
    };
  }, [cancel]);

  const active = () => state.current.mounted;
  const current = (generation: number) =>
    active() && state.current.generation === generation;
  return {
    active,
    current,
    cancel,
    begin() {
      cancel();
      return state.current.generation;
    },
    receive(generation: number, id: string | null) {
      if (!current(generation)) {
        if (id) dispose(id);
        return false;
      }
      state.current.id = id;
      return true;
    },
    take(id: string) {
      if (!active() || state.current.id !== id) return false;
      state.current.id = null;
      state.current.generation++;
      return true;
    },
  };
}
