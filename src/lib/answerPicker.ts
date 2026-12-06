// The answer picker's rules: what a search matches, and the mark limit.
// Kept apart from the component so they can be tested on their own.

/** How many answers of one session can be marked. */
export const MAX_MARKS = 10;

export interface PickerItem {
  id: string;
  question: string;
  answer: string;
  marked: boolean;
  /** Still being written, or a question that is still being formed. */
  streaming?: boolean;
  pending?: boolean;
}

/** True when the question or the answer contains every word of the query. */
export function matchesQuery(item: PickerItem, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const haystack = `${item.question}\n${item.answer}`.toLowerCase();
  return words.every((w) => haystack.includes(w));
}

export function filterAnswers(items: PickerItem[], query: string, markedOnly: boolean): PickerItem[] {
  const q = query.trim();
  return items.filter((item) => (!markedOnly || item.marked) && matchesQuery(item, q));
}

/** A new mark is allowed while fewer than MAX_MARKS answers are marked. */
export function canMark(items: PickerItem[]): boolean {
  return items.filter((i) => i.marked).length < MAX_MARKS;
}

/** One line of the answer, for the row under the question. */
export function answerSnippet(answer: string, max = 110): string {
  const flat = answer.replace(/```[\s\S]*?```/g, " [code] ").replace(/[#*_`>]/g, "").replace(/\s+/g, " ").trim();
  return flat.length > max ? `${flat.slice(0, max - 1).trimEnd()}…` : flat;
}
