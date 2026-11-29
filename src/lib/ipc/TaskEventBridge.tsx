import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import type { TaskEvent } from "../../types/contracts";
import { queryKeys } from "../query/keys";
import { TASK_EVENT_CHANNEL } from "./tauri";

/** Keeps query-backed pages synchronized with the controlled backend task stream. */
export function TaskEventBridge() {
  const queryClient = useQueryClient();

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;

    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<TaskEvent>(TASK_EVENT_CHANNEL, () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.tasks.all });
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [queryClient]);

  return null;
}
