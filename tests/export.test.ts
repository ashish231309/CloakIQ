// The transcript export: header, timeline, speaker labels, file name.
import test from "node:test";
import assert from "node:assert/strict";
import { buildTranscriptText, clockTime, formatDuration, transcriptFileName } from "../src/lib/export";
import type { QAPair } from "../src/store/useStore";

const at = (h: number, m: number) => new Date(2026, 11, 3, h, m, 0).getTime();

const qa = (over: Partial<QAPair> = {}): QAPair => ({
  question: "what is a closure",
  answer: "A closure is a function that remembers its scope.",
  feature: "ai-answer",
  timestamp: at(14, 6),
  ...over,
});

test("clockTime and formatDuration", () => {
  assert.equal(clockTime(at(9, 5)), "09:05");
  assert.equal(clockTime(at(14, 30)), "14:30");
  assert.equal(formatDuration(undefined), "—");
  assert.equal(formatDuration(0), "—");
  assert.equal(formatDuration(45), "45s");
  assert.equal(formatDuration(125), "2m 5s");
  assert.equal(formatDuration(3725), "1h 2m 5s");
});

test("the header names the app, the date and the duration", () => {
  const text = buildTranscriptText({ startedAt: at(14, 0), durationSeconds: 600, companyName: "Acme Corp", position: "Backend Engineer" });
  assert.match(text, /^CloakIQ transcript\n/);
  assert.ok(text.includes("Date: 2026-12-03 14:00"));
  assert.ok(text.includes("Interview: Acme Corp — Backend Engineer"));
  assert.ok(text.includes("Duration: 10m 0s"));
});

test("transcript lines are labelled Interviewer and answers AI", () => {
  const text = buildTranscriptText({
    startedAt: at(14, 0),
    transcript: [{ at: at(14, 1), text: "okay thanks" }, { at: at(14, 2), text: "what is a closure" }],
    qa: [qa()],
  });
  assert.ok(text.includes(`[${clockTime(at(14, 1))}] Interviewer: okay thanks`));
  assert.ok(text.includes(`[${clockTime(at(14, 2))}] Interviewer: what is a closure`));
  assert.ok(text.includes(`[${clockTime(at(14, 6))}] Interviewer: what is a closure`));
  assert.ok(text.includes(`[${clockTime(at(14, 6))}] AI: A closure is a function that remembers its scope.`));
  // The timeline is in the order things happened.
  assert.ok(text.indexOf("okay thanks") < text.indexOf("AI:"));
});

test("a question the user asked is labelled You", () => {
  const text = buildTranscriptText({
    startedAt: at(14, 0),
    qa: [
      qa({ feature: "chat", question: "explain this error", timestamp: at(14, 10) }),
      qa({ feature: "screen", question: "Screen Analysis", timestamp: at(14, 11) }),
    ],
  });
  assert.ok(text.includes("] You: explain this error"));
  assert.ok(text.includes("] You: Screen Analysis"));
  assert.ok(!text.includes("] Interviewer: explain this error"));
});

test("an empty session says so instead of writing a bare header", () => {
  const text = buildTranscriptText({ startedAt: at(14, 0), transcript: [{ at: at(14, 1), text: "   " }], qa: [] });
  assert.ok(text.includes("(Nothing was recorded in this session.)"));
  assert.ok(text.endsWith("\n"));
});

test("the file name carries the company and the start time", () => {
  assert.equal(transcriptFileName(at(14, 5), "Acme Corp, Inc."), "CloakIQ-transcript-acme-corp-inc-2026-12-03-1405.txt");
  assert.equal(transcriptFileName(at(9, 0)), "CloakIQ-transcript-2026-12-03-0900.txt");
  assert.equal(transcriptFileName(at(9, 0), "  "), "CloakIQ-transcript-2026-12-03-0900.txt");
});

test("a regular call labels its speakers Caller and Callee", () => {
  const text = buildTranscriptText({
    startedAt: at(14, 0), durationSeconds: 300, companyName: "Acme Corp", position: "Pricing",
    mode: "call",
    transcript: [{ at: at(14, 1), text: "can you walk me through the pricing" }],
    qa: [qa({ timestamp: at(14, 2) }), qa({ timestamp: at(14, 3), feature: "chat", question: "what should I say" })],
  });
  assert.ok(text.includes("Call: Acme Corp — Pricing"));
  assert.ok(!text.includes("Interview:"));
  assert.ok(text.includes("] Caller: can you walk me through the pricing"));
  assert.ok(text.includes("] Caller: what is a closure"));
  assert.ok(text.includes("] Callee: what should I say"));
  // An interview (the default, and sessions saved before call mode) keeps its own labels.
  const interview = buildTranscriptText({ startedAt: at(14, 0), transcript: [{ at: at(14, 1), text: "hello" }], qa: [qa()] });
  assert.ok(interview.includes("] Interviewer: hello") && interview.includes("] Interviewer: what is a closure"));
  assert.ok(!interview.includes("Caller"));
});
