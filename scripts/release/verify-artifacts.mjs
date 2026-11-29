import { createHash } from "node:crypto";
import {
  existsSync,
  readFileSync,
  readdirSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { basename, join, relative } from "node:path";

const root = process.argv[2] ?? "src-tauri/target/release/bundle";
const output = process.argv[3] ?? join(root, "SHA256SUMS");
if (!existsSync(root))
  throw new Error(`Bundle directory does not exist: ${root}`);
const excluded = new Set([basename(output), `${basename(output)}.sig`]);
const files = [];
function walk(directory) {
  for (const name of readdirSync(directory).sort()) {
    const path = join(directory, name);
    if (statSync(path).isDirectory()) walk(path);
    else if (!excluded.has(name)) files.push(path);
  }
}
walk(root);
if (!files.length) throw new Error(`No release artifacts found in ${root}`);
const lines = files.map((path) => {
  const digest = createHash("sha256").update(readFileSync(path)).digest("hex");
  return `${digest}  ${relative(root, path).replaceAll("\\", "/")}`;
});
writeFileSync(output, `${lines.join("\n")}\n`, { mode: 0o644 });
console.log(`Wrote ${files.length} checksums to ${output}`);
