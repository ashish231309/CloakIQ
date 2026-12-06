// The latency log: derived timings, the rolling 50-call log, the median
// and the footer line.
import test from "node:test";
import assert from "node:assert/strict";
import {
  LATENCY_LOG_LIMIT,
  clearLatencyLog,
  finalizeLatency,
  formatSeconds,
  getLatencyLog,
  latencyFooter,
  median,
  shortModel,
  medianFirstToken,
  recordLatency,
  subscribeLatency,
} from "../src/lib/latency";

const raw = (over: Partial<Parameters<typeof finalizeLatency>[0]> = {}) => ({
  id: "a",
  kind: "live" as const,
  detectedAt: 1000,
  requestAt: 1400,
  firstTokenAt: 2300,
  doneAt: 5000,
  provider: "groq",
  model: "openai/gpt-oss-20b",
  fallback: false,
  reason: "ok",
  hedged: false,
  ...over,
});

test("derived timings come from the raw timestamps", () => {
  const r = finalizeLatency(raw());
  assert.equal(r.firstTokenMs, 900);
  assert.equal(r.totalMs, 3600);
  assert.equal(r.detectToRequestMs, 400);
});

test("an answer that never produced a token has no first-token time", () => {
  const r = finalizeLatency(raw({ firstTokenAt: null, doneAt: 2000, reason: "failed" }));
  assert.equal(r.firstTokenMs, null);
  assert.equal(r.totalMs, 600);
  assert.equal(r.reason, "failed");
});

test("formatSeconds", () => {
  assert.equal(formatSeconds(900), "0.9 s");
  assert.equal(formatSeconds(0), "0.0 s");
  assert.equal(formatSeconds(994), "1.0 s");
  assert.equal(formatSeconds(12_400), "12 s");
  assert.equal(formatSeconds(null), "—");
  assert.equal(formatSeconds(undefined), "—");
});

test("the footer line is “0.9 s to first word · groq · gpt-oss-20b”", () => {
  assert.equal(latencyFooter(finalizeLatency(raw())), "0.9 s to first word · groq · gpt-oss-20b");
  assert.equal(latencyFooter(null), "");
  // An answer that never produced a token still names its provider and model.
  assert.equal(
    latencyFooter(finalizeLatency(raw({ firstTokenAt: null, model: "gemini-3.6-flash", provider: "gemini" }))),
    "— to first word · gemini · gemini-3.6-flash",
  );
});

test("shortModel drops the provider prefix", () => {
  assert.equal(shortModel("openai/gpt-oss-20b"), "gpt-oss-20b");
  assert.equal(shortModel("gemini-3.6-flash"), "gemini-3.6-flash");
  assert.equal(shortModel("nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free"), "nemotron-3-nano-omni-30b-a3b-reasoning:free");
  assert.equal(shortModel(""), "");
  assert.equal(shortModel(null), "");
});

test("median", () => {
  assert.equal(median([]), null);
  assert.equal(median([3, 1, 2]), 2);
  assert.equal(median([1, 2, 3, 4]), 2.5);
  assert.equal(median([5, Number.NaN]), 5);
});

test("the log keeps the newest 50 calls, newest first", () => {
  clearLatencyLog();
  let notified = 0;
  const off = subscribeLatency(() => { notified += 1; });
  for (let i = 0; i < LATENCY_LOG_LIMIT + 10; i++) {
    recordLatency(finalizeLatency(raw({ id: `r${i}`, requestAt: 1000 + i, firstTokenAt: 2000 + i })));
  }
  off();
  const log = getLatencyLog();
  assert.equal(log.length, LATENCY_LOG_LIMIT);
  assert.equal(log[0].id, `r${LATENCY_LOG_LIMIT + 9}`);
  assert.equal(log[log.length - 1].id, "r10");
  assert.equal(notified, LATENCY_LOG_LIMIT + 10);

  // The median ignores calls that never produced a token.
  recordLatency(finalizeLatency(raw({ id: "failed", firstTokenAt: null, reason: "failed" })));
  assert.equal(medianFirstToken(), 1000);
  clearLatencyLog();
  assert.equal(getLatencyLog().length, 0);
  assert.equal(medianFirstToken(), null);
});
