import { mockIpc } from "./mock";
import { tauriIpc } from "./tauri";

export type * from "./types";
export { TASK_EVENT_CHANNEL } from "./tauri";

/** The only environment switch for frontend IPC. Pages consume this typed facade. */
export const ipc =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window
    ? tauriIpc
    : mockIpc;
