// Labelled sections in an answer.
//
// A coding answer comes back with three headings (Key steps / Code /
// Explanation). This splits such an answer into its sections so the answer
// panel can render each one as a collapsible block. An answer without any
// heading is not sectioned and is rendered exactly as before.

export interface AnswerSection {
  title: string;
  body: string;
}

export interface ParsedAnswer {
  /** Text before the first heading (usually empty). */
  preamble: string;
  sections: AnswerSection[];
}

function cleanTitle(raw: string): string {
  return raw.replace(/\*\*/g, "").replace(/^\s*#+\s*/, "").replace(/[:：]\s*$/, "").trim();
}

/** Returns null when the text has no headings outside a code fence. */
export function parseAnswerSections(text: string): ParsedAnswer | null {
  const lines = (text ?? "").split("\n");
  const sections: AnswerSection[] = [];
  const preamble: string[] = [];
  let current: AnswerSection | null = null;
  let inFence = false;

  for (const line of lines) {
    if (/^\s*```/.test(line)) inFence = !inFence;
    const heading = inFence ? null : /^\s{0,3}#{1,3}\s+(.+?)\s*$/.exec(line);
    if (heading) {
      current = { title: cleanTitle(heading[1]), body: "" };
      sections.push(current);
    } else if (current) {
      current.body += `${current.body ? "\n" : ""}${line}`;
    } else {
      preamble.push(line);
    }
  }

  if (!sections.length) return null;
  return {
    preamble: preamble.join("\n").trim(),
    sections: sections.map((s) => ({ title: s.title, body: s.body.trim() })),
  };
}

/** True while a section is still being written (the last one, mid-stream). */
export function isSectionStreaming(parsed: ParsedAnswer, index: number, isStreaming: boolean): boolean {
  return isStreaming && index === parsed.sections.length - 1;
}
