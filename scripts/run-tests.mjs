#!/usr/bin/env node
// Bundles every tests/**/*.test.ts(x) with esbuild (already installed through
// Vite) and runs the results with Node's built-in test runner.
//
//   npm test                 -> all tests
//   npm test -- ai stealth   -> only tests whose path contains "ai" or "stealth"
//
// "electron" is aliased to tests/stubs/electron.ts so the main-process modules
// can be exercised without an Electron runtime; "koffi" is intercepted inside
// the stealth test itself.
import { build } from "esbuild";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const testsDir = join(root, "tests");
const outDir = mkdtempSync(join(tmpdir(), "cloakiq-tests-"));
const filters = process.argv.slice(2).filter((a) => !a.startsWith("-"));

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    else if (/\.test\.tsx?$/.test(name)) out.push(p);
  }
  return out;
}

const entries = walk(testsDir)
  .filter((f) => filters.length === 0 || filters.some((flt) => relative(testsDir, f).includes(flt)))
  .sort();

if (entries.length === 0) {
  console.error(filters.length ? `No tests match: ${filters.join(", ")}` : "No tests found in tests/");
  process.exit(1);
}

const built = [];
try {
  for (const file of entries) {
    const rel = relative(testsDir, file).replace(/\.tsx?$/, ".mjs").split(sep).join("-");
    const outfile = join(outDir, rel);
    await build({
      entryPoints: [file],
      outfile,
      bundle: true,
      platform: "node",
      format: "esm",
      target: "node20",
      sourcemap: "inline",
      jsx: "automatic",
      absWorkingDir: root,
      loader: {
        ".css": "empty",
        ".png": "dataurl",
        ".jpg": "dataurl",
        ".svg": "dataurl",
        ".webp": "dataurl",
        ".woff2": "dataurl",
      },
      alias: { electron: join(testsDir, "stubs", "electron.ts") },
      // jsdom has native-ish internals and must stay a real import; the heavy
      // document parsers are only ever loaded through dynamic import() at run
      // time in the app and are never executed by the tests.
      external: ["jsdom", "koffi", "electron-store", "pdfjs-dist", "mammoth", "jszip", "sharp"],
      define: {
        "process.env.NODE_ENV": '"test"',
        "import.meta.env": "{}",
      },
      logLevel: "warning",
    });
    built.push(outfile);
  }

  const res = spawnSync(process.execPath, ["--test", ...built], { stdio: "inherit", cwd: root });
  process.exitCode = res.status ?? 1;
} finally {
  rmSync(outDir, { recursive: true, force: true });
}
