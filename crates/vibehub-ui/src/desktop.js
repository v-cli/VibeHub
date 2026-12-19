// Fixed command bridge. Request shape and result handling live in Rust.
export function isDesktop() {
  return globalThis.isTauri === true;
}

export async function readHostVersion() {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("plugin:app|version", {});
}

export async function readAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_read", { request });
}

export async function profileCreateAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_profile_create", {
    request,
  });
}

export async function hubEditAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_hub_edit", { request });
}

export async function hubCreateAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_hub_create", { request });
}

export async function hubUnlinkAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_hub_unlink", { request });
}

export async function metadataAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_metadata", { request });
}

export async function registerAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_registration", {
    request,
  });
}

export async function excludeAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_exclude", { request });
}

export async function handoffAtlas(request) {
  if (!isDesktop()) throw new Error("Desktop IPC unavailable");
  return globalThis.__TAURI_INTERNALS__.invoke("atlas_handoff", { request });
}
