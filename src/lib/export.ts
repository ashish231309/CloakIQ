// Transcript export.
//
// Builds a plain-text timeline of a session and saves it to the user's
// Downloads folder through a main-process handler. There is deliberately no
// native save dialog: a system dialog is a window the capture exclusion does
// not cover, so it would be the one thing on screen during a screen share that
// CloakIQ cannot hide.

import type { QAPair, TranscriptSegment } from "../store/useStore";
import { otherSpeaker, selfSpeaker, type SessionMode } from "./mode";

export interface TranscriptExport {
  /** When the session started (ms since the epoch). */
  startedAt: number;
  durationSeconds?: number;
  companyName?: string;
  position?: string;
  transcript?: TranscriptSegment[];
  qa?: QAPair[];
  /** A regular call labels its speakers Caller and Callee. */
  mode?: SessionMode;
}

const pad = (n: number): string => String(n).padStart(2, "0");

/** "[14:05]" — local wall-clock time. */
export function clockTime(ts: number): string {
  const d = new Date(ts);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function formatDuration(seconds: number | undefined): string {
  if (!seconds || seconds <= 0) return "—";
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = Math.floor(seconds % 60);
  if (h > 0) return `${h}h ${m}m ${s}s`;
  return m > 0 ? `${m}m ${s}s` : `${s}s`;
}

/** Who is speaking on the question line: the other person heard live, or the user. */
function questionSpeaker(feature: QAPair["feature"], mode: SessionMode): string {
  return feature === "ai-answer" ? otherSpeaker(mode) : selfSpeaker(mode);
}

/**
 * Header (app, date, duration), then one timeline: every transcript line as
 * "[HH:MM] Interviewer: …" and every question and answer as
 * "[HH:MM] Interviewer/You: …" and "[HH:MM] AI: …", in the order they
 * happened.
 */
export function buildTranscriptText(input: TranscriptExport): string {
  const started = new Date(input.startedAt);
  const date = `${started.getFullYear()}-${pad(started.getMonth() + 1)}-${pad(started.getDate())}`;
  const lines: string[] = [
    "CloakIQ transcript",
    `Date: ${date} ${clockTime(input.startedAt)}`,
  ];
  const where = [input.companyName, input.position].map((v) => (v ?? "").trim()).filter(Boolean).join(" — ");
  const mode: SessionMode = input.mode === "call" ? "call" : "interview";
  if (where) lines.push(`${mode === "call" ? "Call" : "Interview"}: ${where}`);
  lines.push(`Duration: ${formatDuration(input.durationSeconds)}`);
  lines.push("");

  const events: { at: number; order: number; text: string }[] = [];
  for (const segment of input.transcript ?? []) {
    if (!segment.text.trim()) continue;
    events.push({ at: segment.at, order: 0, text: `[${clockTime(segment.at)}] ${otherSpeaker(mode)}: ${segment.text.trim()}` });
  }
  for (const pair of input.qa ?? []) {
    events.push({ at: pair.timestamp, order: 1, text: `[${clockTime(pair.timestamp)}] ${questionSpeaker(pair.feature, mode)}: ${pair.question.trim()}` });
    events.push({ at: pair.timestamp, order: 2, text: `[${clockTime(pair.timestamp)}] AI: ${pair.answer.trim()}` });
  }
  events.sort((a, b) => a.at - b.at || a.order - b.order);

  if (!events.length) lines.push("(Nothing was recorded in this session.)");
  for (const event of events) lines.push(event.text);
  return `${lines.join("\n")}\n`;
}

/** "CloakIQ-transcript-acme-corp-2026-12-03-1405.txt" */
export function transcriptFileName(startedAt: number, companyName?: string): string {
  const d = new Date(startedAt);
  const stamp = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}-${pad(d.getHours())}${pad(d.getMinutes())}`;
  const slug = (companyName ?? "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);
  return `CloakIQ-transcript-${slug ? `${slug}-` : ""}${stamp}.txt`;
}

export interface SaveResult {
  ok: boolean;
  path?: string;
  error?: string;
}

/** Writes the transcript to Downloads and returns where it went. */
export async function saveTranscript(input: TranscriptExport): Promise<SaveResult> {
  const text = buildTranscriptText(input);
  try {
    return await window.cloakiq.exportTranscript(transcriptFileName(input.startedAt, input.companyName), text);
  } catch (err) {
    return { ok: false, error: err instanceof Error ? err.message : String(err) };
  }
}

/** Copies the transcript to the clipboard; false when the clipboard is unavailable. */
export async function copyTranscript(input: TranscriptExport): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(buildTranscriptText(input));
    return true;
  } catch {
    return false;
  }
}
