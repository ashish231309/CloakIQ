#!/usr/bin/env node
// jsdom smoke suite: boots the real renderer (src/App.tsx) against a stubbed
// `window.cloakiq` bridge and a stubbed `fetch`, then drives it the way a user
// would (start, ask, page, chat, open settings).
//
//   npm run test:smoke
import { build } from "esbuild";
import { spawnSync } from "node:child_process";
import { mkdirSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const entry = join(root, "tests", "smoke", "app.smoke.tsx");
// The bundle imports jsdom at run time, so it has to live somewhere Node's
// module resolution can reach node_modules from — not the OS temp directory.
const outDir = join(root, "node_modules", ".cache", "cloakiq-smoke");
mkdirSync(outDir, { recursive: true });
const outfile = join(outDir, "app.smoke.mjs");

try {
  await build({
    entryPoints: [entry],
    outfile,
    bundle: true,
    platform: "node",
    format: "esm",
    target: "node20",
    jsx: "automatic",
    absWorkingDir: root,
    nodePaths: [join(root, "node_modules")],
    loader: {
      ".css": "empty",
      ".png": "dataurl",
      ".jpg": "dataurl",
      ".svg": "dataurl",
      ".webp": "dataurl",
      ".woff2": "dataurl",
      ".woff": "dataurl",
    },
    external: ["jsdom", "koffi", "electron", "electron-store", "pdfjs-dist", "mammoth", "jszip", "sharp"],
    define: {
      "process.env.NODE_ENV": '"test"',
      "import.meta.env": "{}",
    },
    logLevel: "warning",
  });

  const res = spawnSync(process.execPath, [outfile], { stdio: "inherit", cwd: root });
  process.exitCode = res.status ?? 1;
} finally {
  rmSync(outDir, { recursive: true, force: true });
}
