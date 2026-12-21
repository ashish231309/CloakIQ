#!/usr/bin/env node
// The Rust workspace and the Electron app are one product, so they carry one
// version. This fails when rust/Cargo.toml and package.json disagree, or when
// a crate sets its own version instead of inheriting the workspace's.
//
//   node scripts/check-rust-version.mjs
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

/** The `version = "..."` of a TOML section, or null when it has none. */
function sectionVersion(toml, section) {
  const lines = toml.split(/\r?\n/);
  const start = lines.findIndex((line) => line.trim() === `[${section}]`);
  if (start === -1) return null;
  for (const line of lines.slice(start + 1)) {
    if (line.trim().startsWith("[")) break;
    const match = line.match(/^\s*version\s*=\s*"([^"]+)"/);
    if (match) return match[1];
  }
  return null;
}

const appVersion = JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version;
const cargo = readFileSync(join(root, "rust", "Cargo.toml"), "utf8");
const problems = [];

const rustVersion = sectionVersion(cargo, "workspace.package");
if (rustVersion === null) {
  problems.push("rust/Cargo.toml has no [workspace.package] version");
} else if (rustVersion !== appVersion) {
  problems.push(`rust/Cargo.toml is ${rustVersion}, package.json is ${appVersion}`);
}

const cratesDir = join(root, "rust", "crates");
for (const crate of readdirSync(cratesDir)) {
  const manifest = readFileSync(join(cratesDir, crate, "Cargo.toml"), "utf8");
  if (!/^\s*version\.workspace\s*=\s*true\s*$/m.test(manifest)) {
    problems.push(`rust/crates/${crate}/Cargo.toml does not inherit the workspace version`);
  }
}

if (problems.length > 0) {
  for (const problem of problems) console.error(`Version mismatch: ${problem}`);
  process.exit(1);
}
console.log(`Rust workspace ${rustVersion} matches the app version ${appVersion}.`);
