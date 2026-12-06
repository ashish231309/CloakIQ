// The rules behind the AI notes written after a call.
import test from "node:test";
import assert from "node:assert/strict";
import { NOTES_MAX_CHARS, NOTES_MIN_WORDS, buildNotesPrompt, cleanNotes, countWords, notesSections, transcriptText, wantsNotes, type NotesMode } from "../src/lib/notes";

const seg = (at: number, text: string) => ({ at, text });
const words = (n: number) => Array.from({ length: n }, (_, i) => `w${i}`).join(" ");

test("notes need at least twenty words of transcript", () => {
  assert.equal(NOTES_MIN_WORDS, 20);
  assert.equal(wantsNotes([]), false);
  assert.equal(wantsNotes([seg(0, words(19))]), false);
  assert.equal(wantsNotes([seg(0, words(10)), seg(1000, words(10))]), true);
  assert.equal(wantsNotes([seg(0, "   ")]), false);
  assert.equal(countWords("  one   two\nthree "), 3);
});

test("the transcript text carries a clock time per segment", () => {
  const text = transcriptText([seg(1_000_000, "hello there"), seg(1_000_000 + 75_000, "what is a closure"), seg(1_000_000 + 3_661_000, "thanks")]);
  assert.equal(text, "[00:00] hello there\n[01:15] what is a closure\n[61:01] thanks");
  assert.equal(transcriptText([]), "");
});

test("a long transcript keeps its start and its end and stays near the cap", () => {
  const segments = Array.from({ length: 400 }, (_, i) => seg(i * 5000, `line ${i} ${words(8)}`));
  const text = transcriptText(segments);
  assert.ok(text.length <= NOTES_MAX_CHARS, `length ${text.length}`);
  assert.ok(text.startsWith("[00:00] line 0 "), "keeps the first line");
  assert.ok(text.endsWith("line 399 w0 w1 w2 w3 w4 w5 w6 w7"), "keeps the last line");
  assert.ok(text.includes("middle of the call omitted"));
  // No line is cut in half.
  for (const line of text.split("\n")) assert.ok(line === "" || line.startsWith("[") || line.startsWith("…"), line.slice(0, 30));
});

test("an oversized single line is hard-cut rather than sent whole", () => {
  const text = transcriptText([seg(0, "x".repeat(20_000))]);
  assert.ok(text.length <= NOTES_MAX_CHARS);
});

test("the interview prompt asks for the five interview sections", () => {
  const prompt = buildNotesPrompt("[00:00] tell me about yourself", "interview");
  assert.deepEqual(notesSections("interview").map((s) => s[0]), ["Summary", "Questions asked", "How you answered", "Follow-ups", "What to improve"]);
  for (const title of notesSections("interview")) assert.ok(prompt.includes(`## ${title[0]}`), title[0]);
  assert.ok(prompt.includes("TRANSCRIPT\n[00:00] tell me about yourself"));
  assert.ok(prompt.includes("job interview"));
});

test("the call prompt uses the regular-call template", () => {
  const prompt = buildNotesPrompt("[00:00] hi", "call");
  assert.deepEqual(notesSections("call").map((s) => s[0]), ["Summary", "Key points", "Decisions", "Action items", "What to improve"]);
  assert.ok(prompt.includes("regular call"));
  assert.ok(!prompt.includes("Questions asked"));
  const modes: NotesMode[] = ["interview", "call"];
  assert.equal(modes.length, 2);
});

test("the model's reply is tidied before it is stored", () => {
  assert.equal(cleanNotes("```markdown\n## Summary\nAll good.\n```"), "## Summary\nAll good.");
  assert.equal(cleanNotes("\n\n## Summary\n\n\nAll good.\n\n"), "## Summary\n\nAll good.");
  assert.equal(cleanNotes("   "), "");
  assert.ok(cleanNotes("y".repeat(9000)).length <= 8001);
});
