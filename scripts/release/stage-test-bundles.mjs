import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { copyFile, mkdir, readdir, stat, writeFile } from "node:fs/promises";
import { join } from "node:path";

const [bundle, output, platform, requested] = process.argv.slice(2);
const platforms = {
  "windows-x64": { msi: "msi", exe: "nsis" },
  "macos-universal": { dmg: "dmg" },
  "linux-x64": { AppImage: "appimage", deb: "deb", rpm: "rpm" },
};
const formats = Object.hasOwn(platforms, platform) ? platforms[platform] : null;
if (
  !bundle ||
  !output ||
  !formats ||
  requested !== Object.keys(formats).join(",")
) {
  throw new Error(
    "Specify the bundle directory, output directory and exact platform formats.",
  );
}

const installers = [];
for (const [extension, directory] of Object.entries(formats)) {
  const folder = join(bundle, directory);
  const files = (await readdir(folder, { withFileTypes: true })).filter(
    (file) => file.name.endsWith(`.${extension}`),
  );
  if (
    files.length !== 1 ||
    !files[0].isFile() ||
    !/^[A-Za-z0-9._+-]+$/.test(files[0].name)
  ) {
    throw new Error(
      `Expected exactly one regular ${extension} installer for ${platform}.`,
    );
  }
  const { name } = files[0];
  const path = join(folder, name);
  if ((await stat(path)).size === 0)
    throw new Error(`Empty installer: ${name}.`);
  installers.push({ path, name });
}

// Create a fresh output only after every expected format has been found.
await mkdir(output);
const lines = [];
for (const { path, name } of installers.sort((a, b) =>
  a.name.localeCompare(b.name),
)) {
  const staged = join(output, name);
  await copyFile(path, staged);
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(staged)) hash.update(chunk);
  lines.push(`${hash.digest("hex")}  ${name}`);
}
await writeFile(
  join(output, `SHA256SUMS-${platform}.txt`),
  `${lines.join("\n")}\n`,
  { flag: "wx" },
);
console.log(`Staged ${installers.length} ${platform} test installers.`);
