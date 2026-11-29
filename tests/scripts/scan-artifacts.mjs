import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const root = process.argv[2] ?? "test-results";
if (!existsSync(root)) {
  console.error(`Artifact directory does not exist: ${root}`);
  process.exit(1);
}
const patterns = [
  /-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----/,
  /\bAKIA[0-9A-Z]{16}\b/,
  /\bgh[pousr]_[A-Za-z0-9]{20,}\b/,
  /\bgithub_pat_[A-Za-z0-9_]{20,}\b/,
  /https?:\/\/[^\s/:]+:[^\s/@]+@/,
];
const violations = [];

function walk(directory) {
  for (const name of readdirSync(directory)) {
    const path = join(directory, name);
    if (statSync(path).isDirectory()) {
      walk(path);
      continue;
    }
    const value = readFileSync(path, "utf8");
    if (patterns.some((pattern) => pattern.test(value))) {
      violations.push(relative(process.cwd(), path));
    }
  }
}

walk(root);
if (violations.length) {
  console.error(
    `Credential-shaped data found in artifacts:\n${violations.join("\n")}`,
  );
  process.exit(1);
}
console.log(`Artifact secret scan passed: ${root}`);
