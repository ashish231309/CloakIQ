#!/usr/bin/env node
// Reads back what a CI job published with rust-ci-report.mjs or
// rust-ci-blob.mjs, through the GitHub API (gh must be signed in).
//
//   node scripts/ci-read.mjs <run-id>                  every report of the run
//   node scripts/ci-read.mjs <run-id> --blob <label> <out-file>
//                                                      one published file
//
// A report is the text of the ".ci-report/<name>" annotations of a job, in
// the order of their line numbers; a blob is the base64 of the
// ".ci-blob/<label>" annotations.

import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";

const [runId, mode, label, outFile] = process.argv.slice(2);
if (!runId || (mode && (mode !== "--blob" || !label || !outFile))) {
  console.error("usage: ci-read.mjs <run-id> [--blob <label> <out-file>]");
  process.exit(2);
}

// One JSON object per line, across all pages.
const gh = (path, filter) =>
  execFileSync("gh", ["api", "--paginate", path, "--jq", filter], { encoding: "utf8", maxBuffer: 1 << 28 })
    .split("\n")
    .filter((line) => line.trim())
    .map((line) => JSON.parse(line));
const jobs = gh(`repos/{owner}/{repo}/actions/runs/${runId}/jobs?per_page=100`, ".jobs[]").filter((j) => j.check_run_url);
const prefix = mode === "--blob" ? ".ci-blob/" : ".ci-report/";

for (const job of jobs) {
  const id = String(job.check_run_url).split("/").pop();
  const annotations = gh(`repos/{owner}/{repo}/check-runs/${id}/annotations?per_page=100`, ".[]")
    .filter((a) => a.path.startsWith(prefix) && (mode !== "--blob" || a.path === `${prefix}${label}`))
    .sort((a, b) => a.start_line - b.start_line);
  if (!annotations.length) continue;
  if (mode === "--blob") {
    const data = Buffer.from(annotations.map((a) => a.message).join(""), "base64");
    writeFileSync(outFile, data);
    console.log(`${job.name}: wrote ${data.length} bytes to ${outFile}`);
    continue;
  }
  const names = [...new Set(annotations.map((a) => a.path))];
  for (const name of names) {
    console.log(`\n######## ${job.name} — ${name.slice(prefix.length)} ########`);
    console.log(annotations.filter((a) => a.path === name).map((a) => a.message).join(""));
  }
}
