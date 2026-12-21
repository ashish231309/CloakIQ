// AI notes written after a call.
//
// Everything in here is plain text work (counting words, trimming a long
// transcript, building the prompt, tidying the model's reply) so it can be
// tested without a provider. The one model call lives in `requestNotes`.

import type { TranscriptSegment } from "../store/useStore";
import { streamWithFallback, type ProviderName } from "./ai";
import { activeProviderKey, usableApiKeys } from "./providerState";
import type { Settings } from "../store/useStore";

/** Below this many words a call is too short to be worth notes. */
export const NOTES_MIN_WORDS = 20;
/** A long transcript is trimmed to about this many characters before it is sent. */
export const NOTES_MAX_CHARS = 6000;
/** Notes stored with a session are capped at this many characters. */
export const NOTES_MAX_LENGTH = 8000;

export type NotesMode = "interview" | "call";

export function countWords(text: string): number {
  return (text ?? "").trim().split(/\s+/).filter(Boolean).length;
}

export function transcriptWordCount(segments: TranscriptSegment[] = []): number {
  return segments.reduce((n, s) => n + countWords(s.text), 0);
}

/** The call was long enough for notes to be worth generating. */
export function wantsNotes(segments: TranscriptSegment[] = []): boolean {
  return transcriptWordCount(segments) >= NOTES_MIN_WORDS;
}

function clock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

/** One line per segment: "[03:12] text", times relative to the first segment. */
function transcriptLines(segments: TranscriptSegment[]): string[] {
  const start = segments[0]?.at ?? 0;
  return segments
    .filter((s) => s.text.trim())
    .map((s) => `[${clock(s.at - start)}] ${s.text.trim()}`);
}

/**
 * The transcript as text, at most `maxChars` long. A long call keeps its
 * beginning and its end (the most recent questions are the ones the notes
 * need most) and drops the middle, cut at line boundaries.
 */
export function transcriptText(segments: TranscriptSegment[] = [], maxChars = NOTES_MAX_CHARS): string {
  const lines = transcriptLines(segments);
  const full = lines.join("\n");
  if (full.length <= maxChars) return full;

  const marker = "[… middle of the call omitted …]";
  const budget = maxChars - marker.length - 2;
  const headBudget = Math.floor(budget * 0.4);
  const tailBudget = budget - headBudget;

  const head: string[] = [];
  let used = 0;
  for (const line of lines) {
    const add = line.length + (head.length ? 1 : 0);
    if (used + add > headBudget) break;
    head.push(line);
    used += add;
  }
  const tail: string[] = [];
  used = 0;
  for (let i = lines.length - 1; i >= head.length; i--) {
    const line = lines[i];
    const add = line.length + (tail.length ? 1 : 0);
    if (used + add > tailBudget) break;
    tail.unshift(line);
    used += add;
  }
  // Nothing fit (one enormous line): fall back to a hard cut so the result
  // always stays within the budget.
  if (!head.length && !tail.length) return `${full.slice(0, headBudget)}\n${marker}\n${full.slice(-tailBudget)}`;
  return [...head, marker, ...tail].join("\n");
}

const INTERVIEW_SECTIONS = [
  ["Summary", "Two or three sentences on what the call covered."],
  ["Questions asked", "A numbered list of the questions the interviewer asked. Paraphrase closely and keep the wording where it matters."],
  ["How you answered", "For each question that was answered, one line on what the candidate said. Write \"not answered\" where they did not answer."],
  ["Follow-ups", "What to send, study or prepare before the next round — or \"None\"."],
  ["What to improve", "Two or three specific, actionable points. No praise, no filler."],
] as const;

const CALL_SECTIONS = [
  ["Summary", "Two or three sentences on what the call was about."],
  ["Key points", "The main points raised, as a short bullet list."],
  ["Decisions", "What was agreed — or \"None\"."],
  ["Action items", "Who does what next — or \"None\"."],
  ["What to improve", "Two or three specific, actionable points for the next call. No praise, no filler."],
] as const;

export function notesSections(mode: NotesMode): readonly (readonly [string, string])[] {
  return mode === "call" ? CALL_SECTIONS : INTERVIEW_SECTIONS;
}

/** The prompt sent to the model for one call's notes. */
export function buildNotesPrompt(transcript: string, mode: NotesMode = "interview"): string {
  const kind = mode === "call" ? "a regular call" : "a job interview";
  const sections = notesSections(mode)
    .map(([title, hint]) => `## ${title}\n${hint}`)
    .join("\n\n");
  return `You are writing private notes for the user after ${kind}. Use ONLY the transcript below. It comes from speech-to-text, so names and technical terms may be misheard — never invent details that are not in it.

Write markdown with exactly these sections, in this order, each as a "## " heading:

${sections}

Keep the whole thing under 350 words. Add no other section and no preamble.

TRANSCRIPT
${transcript}`;
}

/** Tidies the model's reply: no code fence, no stray whitespace, capped length. */
export function cleanNotes(raw: string): string {
  let text = (raw ?? "").trim();
  const fence = text.match(/^```(?:markdown|md)?\s*\n([\s\S]*?)\n```\s*$/i);
  if (fence) text = fence[1].trim();
  text = text.replace(/\n{3,}/g, "\n\n").trim();
  return text.length > NOTES_MAX_LENGTH ? `${text.slice(0, NOTES_MAX_LENGTH).trimEnd()}…` : text;
}

/**
 * Asks the active provider for notes on a transcript. Resolves to the notes
 * text; throws when there is no usable key (the caller then skips notes) or
 * when every provider fails.
 */
export async function requestNotes(
  settings: Settings,
  segments: TranscriptSegment[],
  mode: NotesMode = "interview",
  signal?: AbortSignal,
): Promise<string> {
  const key = activeProviderKey(settings);
  if (!key) throw new Error("No API key for the active provider — notes were skipped.");
  const text = transcriptText(segments);
  if (!text) throw new Error("There is no transcript to summarise.");

  const stream = streamWithFallback(
    settings.activeProvider as ProviderName,
    {
      prompt: buildNotesPrompt(text, mode),
      messages: [],
      model: settings.activeModel,
      apiKey: key,
      maxTokens: 900,
      signal: signal ?? AbortSignal.timeout(60000),
      reasoningEffort: "low",
    },
    usableApiKeys(settings),
    settings.autoSwitchProvider ?? true,
    undefined,
    settings.modelSpeed,
    undefined,
    settings.modelSpeedAt,
  );
  let full = "";
  for await (const chunk of stream) full += chunk;
  const notes = cleanNotes(full);
  if (!notes) throw new Error("The model returned no notes.");
  return notes;
}
