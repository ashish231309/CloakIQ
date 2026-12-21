#!/usr/bin/env node
// Publishes a file from the runner to the job's check run, as base64 chunks in
// annotations, so it can be read back with the GitHub API when artifacts and
// logs cannot be downloaded.
//
//   node scripts/rust-ci-blob.mjs <file> <label>
//
// The chunks are annotations on the path ".ci-blob/<label>", one per line
// number, titled "<label> <n>/<total>". Read them back with
//   GET /repos/{owner}/{repo}/check-runs/{id}/annotations
// and join the messages in the order of their titles.
//
// Needs GITHUB_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID and CHECK_NAME.

import { readFileSync } from "node:fs";

const [file, label] = process.argv.slice(2);
if (!file || !label) {
  console.error("usage: rust-ci-blob.mjs <file> <label>");
  process.exit(2);
}

const CHUNK = 60000;
const BATCH = 50;
const data = readFileSync(file).toString("base64");
const chunks = [];
for (let i = 0; i < data.length; i += CHUNK) chunks.push(data.slice(i, i + CHUNK));

const { GITHUB_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID, CHECK_NAME } = process.env;
if (!GITHUB_TOKEN || !GITHUB_REPOSITORY || !GITHUB_RUN_ID) {
  console.log(`${label}: ${chunks.length} chunk(s), ${data.length} base64 characters (not published: no token)`);
  process.exit(0);
}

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

try {
  const jobs = await api(`/repos/${GITHUB_REPOSITORY}/actions/runs/${GITHUB_RUN_ID}/jobs?per_page=100`);
  const job = jobs.jobs.find((j) => j.name === CHECK_NAME) ?? jobs.jobs[0];
  const checkRunId = String(job.check_run_url).split("/").pop();
  for (let i = 0; i < chunks.length; i += BATCH) {
    const annotations = chunks.slice(i, i + BATCH).map((chunk, j) => {
      const n = i + j + 1;
      return {
        path: `.ci-blob/${label}`,
        start_line: n,
        end_line: n,
        annotation_level: "notice",
        title: `${label} ${n}/${chunks.length}`,
        message: chunk,
      };
    });
    await api(`/repos/${GITHUB_REPOSITORY}/check-runs/${checkRunId}`, {
      method: "PATCH",
      body: JSON.stringify({
        output: {
          title: `${label}: ${chunks.length} chunk(s)`,
          summary: "base64 chunks written by scripts/rust-ci-blob.mjs",
          annotations,
        },
      }),
    });
  }
  console.log(`published ${label} (${chunks.length} chunk(s)) to check run ${checkRunId}`);
} catch (err) {
  console.log(`could not publish ${label}: ${err.message}`);
  process.exitCode = 1;
}
