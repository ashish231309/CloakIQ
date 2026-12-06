#!/usr/bin/env node
// The compiled main process must still contain the four stealth
// markers, and the app must not have grown an update feed or a dialog.
//
//   npm run check:stealth            (run after `npm run build`)
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const main = join(root, "out", "main", "index.js");
const preload = join(root, "out", "preload", "index.js");

const problems = [];
if (!existsSync(main)) problems.push("out/main/index.js is missing — run `npm run build` first");
if (!existsSync(preload)) problems.push("out/preload/index.js is missing — run `npm run build` first");

const mainText = existsSync(main) ? readFileSync(main, "utf8") : "";
const preloadText = existsSync(preload) ? readFileSync(preload, "utf8") : "";

const mustHave = [
  ["setContentProtection", mainText, "out/main/index.js"],
  ["user32.dll", mainText, "out/main/index.js"],
  ["SetWindowDisplayAffinity", mainText, "out/main/index.js"],
  ["GetWindowDisplayAffinity", mainText, "out/main/index.js"],
  // Listening may only start on its own after this gate reports ready.
  ["cloakiq:audio-ready", mainText, "out/main/index.js"],
  ["[CloakIQ Stealth]", mainText, "out/main/index.js"],
];
for (const [marker, text, where] of mustHave) {
  const n = text.split(marker).length - 1;
  if (n === 0) problems.push(`${where} is missing the stealth marker "${marker}"`);
  else console.log(`  ok  ${marker} × ${n}`);
}

// No native dialogs. No start-up network to a release/update feed.
const mustNotHave = [
  ["autoUpdater", mainText, "out/main/index.js"],
  ["electron-updater", mainText, "out/main/index.js"],
  ["latest.yml", mainText, "out/main/index.js"],
  ["showMessageBox", mainText, "out/main/index.js"],
  ["showOpenDialog", mainText, "out/main/index.js"],
  ["showSaveDialog", mainText, "out/main/index.js"],
  ["checkForUpdates", preloadText, "out/preload/index.js"],
];
for (const [marker, text, where] of mustNotHave) {
  if (text.includes(marker)) problems.push(`${where} must not contain "${marker}"`);
}

if (problems.length) {
  console.error("\nStealth check FAILED:");
  for (const p of problems) console.error(`  ✗ ${p}`);
  process.exit(1);
}
console.log("\nStealth check passed: 6 markers present, no updater, no native dialogs.");
