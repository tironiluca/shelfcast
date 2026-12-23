// Collects the licences of everything inside the program, which has to carry them with it.
// Run after `ng build` and before `cargo build --release`:
//
//   node scripts/notices.mjs [target]
//
// The service then has them at /third-party-licenses.txt.

import { execFileSync } from "node:child_process";
import {
  existsSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const ui = join(root, "web/dist/shelfcast");
const target = process.argv[2];

const metadata = JSON.parse(
  execFileSync(
    "cargo",
    [
      "metadata",
      "--format-version",
      "1",
      "--locked",
      ...(target ? ["--filter-platform", target] : []),
    ],
    { cwd: join(root, "server"), maxBuffer: 256 * 1024 * 1024 },
  ),
);

// Only what ends up in the program: not the tests, and not what is used to build it.
const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
const used = new Set();
const queue = [metadata.resolve.root];
while (queue.length) {
  const id = queue.pop();
  if (used.has(id)) continue;
  used.add(id);
  for (const dep of nodes.get(id).deps) {
    if (dep.dep_kinds.some(({ kind }) => kind === null)) queue.push(dep.pkg);
  }
}
used.delete(metadata.resolve.root);

const byText = new Map();
const withoutFile = [];
const packages = metadata.packages
  .filter(({ id }) => used.has(id))
  .sort(
    (a, b) =>
      a.name.localeCompare(b.name) || a.version.localeCompare(b.version),
  );
for (const {
  name,
  version,
  license,
  license_file,
  repository,
  manifest_path,
} of packages) {
  const folder = dirname(manifest_path);
  const files = new Set(
    readdirSync(folder).filter((file) =>
      /^(licen[cs]e|copying|copyright|notice|unlicense)/i.test(file),
    ),
  );
  if (license_file) files.add(license_file);
  const texts = [...files]
    .map((file) => join(folder, file))
    .filter((file) => existsSync(file) && statSync(file).isFile())
    .map((file) => readFileSync(file, "utf8").replace(/\r\n/g, "\n").trim());
  const label = `${name} ${version} (${license ?? "see the text"})`;
  if (!texts.length) {
    if (!license)
      throw new Error(`${name} ${version} says nothing about its licence`);
    withoutFile.push(`${label}${repository ? `, ${repository}` : ""}`);
  }
  for (const text of texts)
    byText.set(text, [...(byText.get(text) ?? []), label]);
}

const line = "-".repeat(80);
const parts = [
  "Shelfcast is under the MIT licence. It contains the software below, under these licences.",
  "The Rust standard library is under MIT or Apache-2.0. The program for Linux also contains\n" +
    "the musl C library, under MIT: https://musl.libc.org",
  `These come without a file of their own:\n\n${withoutFile.join("\n")}`,
  ...[...byText].map(([text, labels]) => `${labels.join("\n")}\n\n${text}`),
  `The UI\n\n${readFileSync(join(ui, "3rdpartylicenses.txt"), "utf8").trim()}`,
  `The Archivo font\n\n${readFileSync(join(root, "web/node_modules/@fontsource-variable/archivo/LICENSE"), "utf8").trim()}`,
];
const file = join(ui, "browser/third-party-licenses.txt");
writeFileSync(file, parts.join(`\n\n${line}\n\n`) + "\n");
console.log(
  `${packages.length} libraries, ${byText.size} texts, ${withoutFile.length} without one: ${file}`,
);
