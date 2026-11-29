const key = "vibegui:recent-projects:v1";
const limit = 6;

/** Local navigation history only: never persist paths, plans or confirmations. */
export function readRecentProjects(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(value)
      ? [
          ...new Set(
            value.filter(
              (id): id is string =>
                typeof id === "string" && id.length > 0 && id.length <= 256,
            ),
          ),
        ].slice(0, limit)
      : [];
  } catch {
    return [];
  }
}

export function rememberProject(id: string) {
  if (!id || id.length > 256) return;
  try {
    localStorage.setItem(
      key,
      JSON.stringify(
        [id, ...readRecentProjects().filter((item) => item !== id)].slice(
          0,
          limit,
        ),
      ),
    );
  } catch {
    // Storage restrictions must not prevent project navigation.
  }
}

export function clearRecentProjects() {
  try {
    localStorage.removeItem(key);
    return true;
  } catch {
    return false;
  }
}
