import { spawnSync } from "node:child_process";

const allowed = new Set([
  "Apache-2.0",
  "Apache-2.0 OR MIT",
  "MIT OR Apache-2.0",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "BlueOak-1.0.0",
  "CC-BY-4.0",
  "CC0-1.0",
  "ISC",
  "MIT",
  "MIT-0",
  "Python-2.0",
  "Unlicense",
]);
const result = spawnSync("pnpm", ["licenses", "list", "--json"], {
  encoding: "utf8",
});
if (result.error) throw result.error;
if (result.status !== 0) {
  process.stderr.write(result.stderr);
  process.exit(result.status ?? 1);
}
const discovered = Object.keys(JSON.parse(result.stdout)).sort();
const forbidden = discovered.filter((license) => !allowed.has(license));
if (forbidden.length) {
  console.error(
    `Unapproved Node dependency licenses:\n${forbidden.join("\n")}`,
  );
  process.exit(1);
}
console.log(
  `Node dependency license gate passed (${discovered.length} expressions).`,
);
