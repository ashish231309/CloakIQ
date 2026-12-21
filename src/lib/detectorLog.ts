// Opt-in, local-only log of what the question detector decided.
//
// It exists to tune the detector with real interviews: which sentences were
// taken as questions, which were not, and whether Ctrl+0 had to be pressed
// right afterwards (the sign that a question was missed, or that one was
// answered when it should not have been). Nothing here ever leaves the
// machine, and nothing is written unless the user turns the log on.

export interface DetectorLogEntry {
  at: number;
  /** What the interviewer had said. */
  text: string;
  isQuestion: boolean;
  confidence: number;
  reason: string;
  /** The text read as a finished question rather than a fragment. */
  complete: boolean;
  /** The detector was in its lenient "right after an answer" mode. */
  afterAnswer: boolean;
  /** The call had only just started. */
  earlyInCall: boolean;
  /** The speech engine's own confidence in the words, when it reported one. */
  asrConfidence: number | null;
  /** Ctrl+0 was pressed within ten seconds of this verdict. */
  manual: boolean;
}

const STORAGE_KEY = "cloakiq-detector-log";
const LIMIT = 200;
/** A verdict is blamed for a manual send when Ctrl+0 follows it this fast. */
export const MANUAL_WINDOW_MS = 10000;

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function readDetectorLog(): DetectorLogEntry[] {
  const store = storage();
  if (!store) return [];
  try {
    const raw = store.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as DetectorLogEntry[]) : [];
  } catch {
    return [];
  }
}

function write(entries: DetectorLogEntry[]): void {
  const store = storage();
  if (!store) return;
  try {
    store.setItem(STORAGE_KEY, JSON.stringify(entries.slice(-LIMIT)));
  } catch {
    // A full disk or a blocked storage must never break the interview.
  }
}

export function appendDetectorLog(entry: Omit<DetectorLogEntry, "manual">): void {
  write([...readDetectorLog(), { ...entry, manual: false }]);
}

/**
 * Ctrl+0 was pressed: the newest verdict within the window is marked, so the
 * log shows which decisions the user had to correct (or double-check).
 */
export function markManualSend(now = Date.now()): void {
  const entries = readDetectorLog();
  for (let i = entries.length - 1; i >= 0; i--) {
    if (now - entries[i].at > MANUAL_WINDOW_MS) break;
    if (!entries[i].manual) {
      entries[i] = { ...entries[i], manual: true };
      write(entries);
    }
    return;
  }
}

export function clearDetectorLog(): void {
  const store = storage();
  try {
    store?.removeItem(STORAGE_KEY);
  } catch {
    // Nothing to clear.
  }
}

/** The log as plain text, for pasting into a bug report. */
export function formatDetectorLog(entries: DetectorLogEntry[]): string {
  return entries
    .map((e) => {
      const time = new Date(e.at).toLocaleTimeString();
      const verdict = e.isQuestion ? "ASK" : "skip";
      const flags = [
        e.reason,
        `${Math.round(e.confidence * 100)}%`,
        e.complete ? "finished" : "fragment",
        e.afterAnswer ? "after-answer" : "",
        e.earlyInCall ? "early" : "",
        e.asrConfidence === null ? "" : `asr ${Math.round(e.asrConfidence * 100)}%`,
        e.manual ? "CTRL+0" : "",
      ].filter(Boolean).join(" | ");
      return `${time}  ${verdict}  [${flags}]  ${e.text}`;
    })
    .join("\n");
}
