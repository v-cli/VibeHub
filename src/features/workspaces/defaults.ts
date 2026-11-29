import type { WorkspaceRootInput } from "../../lib/ipc";

export function suggestedName(path: string) {
  return (
    path
      .trim()
      .replace(/[\\/]+$/, "")
      .split(/[\\/]/)
      .pop() ?? ""
  );
}

export function defaultWorkspace(
  userAgent = navigator.userAgent,
): WorkspaceRootInput {
  return {
    name: "",
    path: "",
    type: "private",
    platform: /windows/i.test(userAgent)
      ? "windows"
      : /mac/i.test(userAgent)
        ? "macos"
        : /linux/i.test(userAgent)
          ? "linux"
          : "other",
    scanDepth: 1,
    followSymlinks: false,
    excludePatterns: ["node_modules", "dist", "build", "target", ".next"],
    enabled: true,
  };
}
