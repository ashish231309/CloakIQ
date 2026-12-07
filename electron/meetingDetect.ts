/**
 * Notices when a meeting app starts a call.
 *
 * Windows only. Every five seconds it runs `tasklist /FO CSV /V /NH` and looks
 * at the process names and window titles in the output. That is a process
 * listing, not a capture API: it never touches the screen and tells nothing
 * about what is on it, so it cannot make the overlay visible in a share.
 *
 * Browsers are deliberately not watched. Telling a Google Meet tab from any
 * other browser window needs title matching that is too easy to get wrong, so
 * that is left for a later version.
 *
 * The detector only reports changes. What to do about a meeting (prompt,
 * auto-start, offer to stop) is decided by the renderer, and starting to
 * listen waits until the main process says the screen source is warmed up.
 */
import { execFile } from "node:child_process";

export interface MeetingRule {
  id: string;
  name: string;
  /** The process image name, as tasklist prints it. */
  process: RegExp;
  /**
   * Some apps run all day whether or not a call is on (Teams, Slack). For
   * those, the process alone is not enough: a window title that names a
   * meeting or a call has to match as well.
   */
  title?: RegExp;
}

export const MEETING_RULES: MeetingRule[] = [
  { id: "zoom", name: "Zoom", process: /^zoom\.exe$/i, title: /zoom meeting/i },
  { id: "teams", name: "Microsoft Teams", process: /^(?:ms-teams|teams)\.exe$/i, title: /teams[\s\S]*\b(?:meeting|call)\b|\b(?:meeting|call)\b[\s\S]*teams/i },
  { id: "webex", name: "Webex", process: /^(?:webex|ciscowebexstart|atmgr)\.exe$/i },
  { id: "slack", name: "Slack", process: /^slack\.exe$/i, title: /huddle/i },
  { id: "discord", name: "Discord", process: /^discord\.exe$/i },
  { id: "whatsapp", name: "WhatsApp", process: /^whatsapp\.exe$/i },
  { id: "lark", name: "Lark", process: /^(?:lark|feishu)\.exe$/i },
  { id: "chime", name: "Amazon Chime", process: /^chime\.exe$/i },
];

export interface MeetingApp {
  id: string;
  name: string;
  /** The image name that matched. */
  process: string;
  /** The window title that matched, when the rule needed one. */
  title: string;
}

export interface TaskRow {
  image: string;
  title: string;
}

/** One CSV line, with the doubled quotes tasklist uses for a literal quote. */
function parseCsvLine(line: string): string[] {
  const fields: string[] = [];
  let current = "";
  let quoted = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (quoted) {
      if (ch === '"') {
        if (line[i + 1] === '"') {
          current += '"';
          i++;
        } else {
          quoted = false;
        }
      } else {
        current += ch;
      }
    } else if (ch === '"') {
      quoted = true;
    } else if (ch === ",") {
      fields.push(current);
      current = "";
    } else {
      current += ch;
    }
  }
  fields.push(current);
  return fields;
}

/**
 * Parses `tasklist /FO CSV /V /NH` output. The image name is the first column
 * and the window title is the last one ("N/A" for a process with no window).
 */
export function parseTasklistCsv(csv: string): TaskRow[] {
  const rows: TaskRow[] = [];
  for (const line of (csv ?? "").split(/\r?\n/)) {
    if (!line.trim()) continue;
    const fields = parseCsvLine(line);
    const image = (fields[0] ?? "").trim();
    if (!image) continue;
    rows.push({ image, title: (fields[fields.length - 1] ?? "").trim() });
  }
  return rows;
}

/** The meeting apps that look like they are in a call right now, at most one per app. */
export function detectMeetings(rows: TaskRow[]): MeetingApp[] {
  const found = new Map<string, MeetingApp>();
  for (const row of rows) {
    for (const rule of MEETING_RULES) {
      if (found.has(rule.id)) continue;
      if (!rule.process.test(row.image)) continue;
      if (rule.title && !rule.title.test(row.title)) continue;
      found.set(rule.id, { id: rule.id, name: rule.name, process: row.image, title: row.title });
    }
  }
  return [...found.values()];
}

export type TasklistRunner = () => Promise<string>;

/** Runs tasklist and resolves with its output. */
export function tasklistRunner(): TasklistRunner {
  return () =>
    new Promise<string>((resolve, reject) => {
      execFile(
        "tasklist",
        ["/FO", "CSV", "/V", "/NH"],
        { windowsHide: true, maxBuffer: 8 * 1024 * 1024, timeout: 4000 },
        (err, stdout) => {
          if (err) reject(err);
          else resolve(String(stdout));
        },
      );
    });
}

export interface DetectorOptions {
  /** Called with the full list of meeting apps whenever that list changes. */
  onChange: (apps: MeetingApp[]) => void;
  /** A failed listing (tasklist missing, timed out) — the round is skipped. */
  onError?: (err: unknown) => void;
  intervalMs?: number;
  /** Replaces the tasklist call (the unit tests use this). */
  run?: TasklistRunner;
}

/**
 * Starts polling. Returns a function that stops it. Polls never overlap: a
 * listing that takes longer than the interval simply delays the next one.
 */
export function startMeetingDetection(opts: DetectorOptions): () => void {
  const intervalMs = opts.intervalMs ?? 5000;
  const run = opts.run ?? tasklistRunner();
  let stopped = false;
  let busy = false;
  let previous = "";

  const poll = async (): Promise<void> => {
    if (stopped || busy) return;
    busy = true;
    try {
      const apps = detectMeetings(parseTasklistCsv(await run()));
      const signature = apps.map((a) => a.id).sort().join("|");
      if (signature !== previous) {
        previous = signature;
        opts.onChange(apps);
      }
    } catch (err) {
      opts.onError?.(err);
    } finally {
      busy = false;
    }
  };

  void poll();
  const timer = setInterval(() => {
    void poll();
  }, intervalMs);
  return () => {
    stopped = true;
    clearInterval(timer);
  };
}
