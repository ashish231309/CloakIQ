// Per-answer latency log.
//
// Every answer records how long each step took, so the speed work can be
// proved and tuned. The record is stored three ways:
//   • on the answer page itself (the footer line
//     "0.8 s to first word · groq · gpt-oss-20b"),
//   • with the session's question-and-answer list and in history
//     (QAPair.latency — see store/useStore.ts),
//   • in a rolling in-memory log of the last 50 calls shown in
//     Settings → More → Speed log.
//
// Timing only: nothing here changes what an answer contains.

import type { LatencyRecord } from "../store/useStore";

export const LATENCY_LOG_LIMIT = 50;

let log: LatencyRecord[] = [];
const listeners = new Set<() => void>();

/** Adds a finished record (newest first) and notifies the Diagnostics list. */
export function recordLatency(record: LatencyRecord): void {
  log = [record, ...log].slice(0, LATENCY_LOG_LIMIT);
  for (const fn of listeners) fn();
}

/** The last 50 calls, newest first. */
export function getLatencyLog(): LatencyRecord[] {
  return log;
}

export function clearLatencyLog(): void {
  log = [];
  for (const fn of listeners) fn();
}

export function subscribeLatency(fn: () => void): () => void {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

export function median(values: number[]): number | null {
  const sorted = values.filter((v) => Number.isFinite(v)).sort((a, b) => a - b);
  if (!sorted.length) return null;
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

/** Median time from request to first token across the given records. */
export function medianFirstToken(records: LatencyRecord[] = log): number | null {
  return median(records.map((r) => r.firstTokenMs).filter((v): v is number => v !== null));
}

/** "0.9 s" — one decimal under ten seconds, whole seconds above. */
export function formatSeconds(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms)) return "—";
  const s = ms / 1000;
  return s < 10 ? `${s.toFixed(1)} s` : `${Math.round(s)} s`;
}

/** Fills the derived fields of a record from its raw timestamps. */
export function finalizeLatency(raw: {
  id: string;
  kind: LatencyRecord["kind"];
  detectedAt: number;
  requestAt: number;
  firstTokenAt: number | null;
  doneAt: number | null;
  provider: string;
  model: string;
  fallback: boolean;
  reason: string;
  hedged: boolean;
}): LatencyRecord {
  return {
    ...raw,
    firstTokenMs: raw.firstTokenAt === null ? null : Math.max(0, raw.firstTokenAt - raw.requestAt),
    totalMs: raw.doneAt === null ? null : Math.max(0, raw.doneAt - raw.requestAt),
    detectToRequestMs: Math.max(0, raw.requestAt - raw.detectedAt),
  };
}

/** "gpt-oss-20b" from "openai/gpt-oss-20b" — a model without its prefix. */
export function shortModel(model: string | null | undefined): string {
  const m = (model ?? "").trim();
  const slash = m.lastIndexOf("/");
  return slash >= 0 ? m.slice(slash + 1) : m;
}

/**
 * The one-line footer under an answer:
 * "0.8 s to first word · groq · gpt-oss-20b". The caller tints it red when
 * `record.fallback` is set.
 */
export function latencyFooter(record: LatencyRecord | null | undefined): string {
  if (!record) return "";
  const parts = [`${formatSeconds(record.firstTokenMs)} to first word`];
  if (record.provider) parts.push(record.provider);
  const model = shortModel(record.model);
  if (model) parts.push(model);
  return parts.join(" · ");
}
