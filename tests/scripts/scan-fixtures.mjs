import { readdirSync, readFileSync, statSync } from "node:fs";
import { basename, extname, join, relative } from "node:path";

const root = process.cwd();
const ignoredDirectories = new Set([".git", "dist", "node_modules", "target"]);
const forbiddenNames = new Set([
  ".env",
  "id_rsa",
  "id_dsa",
  "id_ecdsa",
  "id_ed25519",
]);
const forbiddenExtensions = new Set([".key", ".p12", ".pfx", ".pem"]);
const secretPatterns = [
  /-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----/,
  /\bAKIA[0-9A-Z]{16}\b/,
  /\bgh[pousr]_[A-Za-z0-9]{20,}\b/,
  /\bgithub_pat_[A-Za-z0-9_]{20,}\b/,
];
const violations = [];

function walk(directory) {
  for (const entry of readdirSync(directory)) {
    if (ignoredDirectories.has(entry) || entry.startsWith("target-")) continue;
    const path = join(directory, entry);
    const stats = statSync(path);
    if (stats.isDirectory()) {
      walk(path);
      continue;
    }

    const relativePath = relative(root, path).replaceAll("\\", "/");
    const name = basename(path);
    const isFixture = relativePath.startsWith("src-tauri/tests/fixtures/");
    const source = isFixture ? readFileSync(path, "utf8") : "";
    if (
      forbiddenNames.has(name) ||
      forbiddenExtensions.has(extname(name).toLowerCase())
    ) {
      violations.push(
        `${relativePath}: private or environment file must be generated at runtime`,
      );
      continue;
    }

    if (!isFixture) continue;
    for (const pattern of secretPatterns) {
      if (pattern.test(source))
        violations.push(`${relativePath}: resembles a real credential`);
    }
  }
}

walk(root);
if (violations.length > 0) {
  console.error(violations.join("\n"));
  process.exit(1);
}
console.log(
  "Fixture security scan passed: no private files or credential-shaped values found.",
);
