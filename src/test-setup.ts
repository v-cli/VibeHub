import "@testing-library/jest-dom/vitest";
// jsdom is provided by the Vitest environment; this project has no @types/jsdom.
// @ts-expect-error JS declarations are not installed
import { JSDOM } from "jsdom";

// Node 25 installs global Storage/localStorage over jsdom's globals. Use
// isolated browser storage per test worker, not Node's shared on-disk store.
const browserStorage = new JSDOM("", { url: "http://localhost" }).window;
Object.defineProperty(globalThis, "Storage", {
  configurable: true,
  value: browserStorage.Storage,
});
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: browserStorage.localStorage,
});
Object.defineProperty(globalThis, "sessionStorage", {
  configurable: true,
  value: browserStorage.sessionStorage,
});

Object.defineProperty(window, "scrollTo", {
  value: () => undefined,
  writable: true,
});
