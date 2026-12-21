#!/usr/bin/env node
// Publishes what cargo printed to the job's check run.
//
// The job log cannot always be downloaded from the machine that runs the
// build, so the compiler's own diagnostics are written to the check run's
// output instead, where the GitHub API can read them.
//
//   node scripts/rust-ci-report.mjs <cargo-json-log> <title> [stderr-log]
//   node scripts/rust-ci-report.mjs - <title> "" <text-log>
//
// Needs GITHUB_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID and CHECK_NAME. Without
// them it prints the report and does nothing else, so it is safe to run
// anywhere.

import { readFileSync } from "node:fs";

const [jsonPath, title = "cargo", errPath, textPath] = process.argv.slice(2);
if (!jsonPath) {
  console.error("usage: rust-ci-report.mjs <cargo-json-log> <title> [stderr-log] [text-log]");
  process.exit(2);
}

const strip = (s) => String(s ?? "").replace(/\u001b\[[0-9;]*m/g, "");
const LIMIT = 60000;

const seen = new Set();
const messages = [];
const plain = [];
let finished = null;
for (const line of (jsonPath === "-" ? "" : readFileSync(jsonPath, "utf8")).split(/\r?\n/)) {
  if (!line.trim()) continue;
  let entry = null;
  try {
    entry = JSON.parse(line);
  } catch {
    plain.push(strip(line));
    continue;
  }
  if (entry.reason === "build-finished") finished = entry.success;
  if (entry.reason !== "compiler-message" || !entry.message) continue;
  const m = entry.message;
  const rendered = strip(m.rendered || m.message || "").trimEnd();
  if (!rendered || seen.has(rendered)) continue;
  seen.add(rendered);
  const span = (m.spans || []).find((s) => s.is_primary) || (m.spans || [])[0];
  messages.push({
    level: m.level || "error",
    rendered,
    file: span?.file_name ?? "",
    line: span?.line_start ?? 0,
    col: span?.column_start ?? 0,
  });
}

const rank = (m) => (m.level === "error" ? 0 : m.level === "warning" ? 1 : 2);
const order = [...messages].sort((a, b) => rank(a) - rank(b));
const errors = messages.filter((m) => m.level === "error").length;
const warnings = messages.filter((m) => m.level === "warning").length;
const outcome = finished === null ? "" : finished ? " — the build finished" : " — the build failed";

// With a text log the report is that file, whole; without one it is the
// compiler's diagnostics and the tail of what the program printed.
let text;
if (textPath) {
  text = `${title}\n\n${strip(readFileSync(textPath, "utf8")).trim().slice(-LIMIT)}\n`;
} else {
  text = `${title}: ${errors} error(s), ${warnings} warning(s)${outcome}\n`;
  let shown = 0;
  for (const m of order) {
    const block = `\n===== ${m.level} ${m.file}:${m.line}:${m.col} =====\n${m.rendered}\n`;
    if (text.length + block.length > LIMIT) break;
    text += block;
    shown += 1;
  }
  if (shown < order.length) text += `\n[… ${order.length - shown} more diagnostic(s) left out …]\n`;

  const tail = (label, body, max = 8000) => {
    const t = body.trim();
    if (t) text += `\n===== ${label} (last ${max} characters) =====\n${t.slice(-max)}\n`;
  };
  tail("program output", plain.join("\n"));
  if (errPath) {
    try {
      tail("stderr", strip(readFileSync(errPath, "utf8")), 6000);
    } catch {
      /* no stderr log */
    }
  }
}

const { GITHUB_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID, CHECK_NAME } = process.env;
if (!GITHUB_TOKEN || !GITHUB_REPOSITORY || !GITHUB_RUN_ID) {
  console.log(text);
  process.exit(0);
}

// The report is published as annotations, because the check run's output text
// is replaced when the job finishes, while annotations are kept. Each chunk is
// one annotation on the path ".ci-report/<title>", numbered by its line.
const CHUNK = 60000;
const chunks = [];
for (let i = 0; i < text.length; i += CHUNK) chunks.push(text.slice(i, i + CHUNK));
const report = chunks.map((chunk, i) => ({
  path: `.ci-report/${title}`,
  start_line: i + 1,
  end_line: i + 1,
  annotation_level: "notice",
  title: `${title} report ${i + 1}/${chunks.length}`,
  message: chunk,
}));
const detail = order
  .filter((m) => m.file)
  .slice(0, 40)
  .map((m) => ({
    path: m.file,
    start_line: Math.max(1, m.line),
    end_line: Math.max(1, m.line),
    annotation_level: m.level === "error" ? "failure" : "warning",
    title: `${m.level} (${title})`,
    message: m.rendered.slice(0, CHUNK),
  }));

const api = async (path, init = {}) => {
  const res = await fetch(`https://api.github.com${path}`, {
    ...init,
    headers: {
      Accept: "application/vnd.github+json",
      Authorization: `Bearer ${GITHUB_TOKEN}`,
      "X-GitHub-Api-Version": "2022-11-28",
      "Content-Type": "application/json",
      ...(init.headers || {}),
    },
  });
  if (!res.ok) throw new Error(`${init.method || "GET"} ${path} → ${res.status} ${await res.text()}`);
  return res.status === 204 ? null : res.json();
};

// Without the API, a workflow command still leaves an annotation behind.
const command = (ann) => {
  const esc = (v) => String(v).replace(/%/g, "%25").replace(/\r/g, "%0D").replace(/\n/g, "%0A");
  process.stdout.write(
    `::${ann.annotation_level === "failure" ? "error" : ann.annotation_level} file=${ann.path},line=${ann.start_line},title=${esc(ann.title)}::${esc(ann.message)}\n`,
  );
};

try {
  const jobs = await api(`/repos/${GITHUB_REPOSITORY}/actions/runs/${GITHUB_RUN_ID}/jobs?per_page=100`);
  const job = jobs.jobs.find((j) => j.name === CHECK_NAME) ?? jobs.jobs[0];
  const checkRunId = String(job.check_run_url).split("/").pop();
  const annotations = [...report, ...detail];
  for (let i = 0; i < annotations.length; i += 50) {
    await api(`/repos/${GITHUB_REPOSITORY}/check-runs/${checkRunId}`, {
      method: "PATCH",
      body: JSON.stringify({
        output: {
          title: `${title}: ${errors} error(s), ${warnings} warning(s)`,
          summary: "Written by scripts/rust-ci-report.mjs",
          annotations: annotations.slice(i, i + 50),
        },
      }),
    });
  }
  console.log(`published ${messages.length} diagnostic(s) to check run ${checkRunId} through the API`);
} catch (err) {
  for (const ann of report) command(ann);
  console.log(`could not publish through the API (${err.message}); used workflow commands`);
}
