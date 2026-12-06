// The answer picker's search, mark limit and snippets.
import test from "node:test";
import assert from "node:assert/strict";
import { MAX_MARKS, answerSnippet, canMark, filterAnswers, matchesQuery, type PickerItem } from "../src/lib/answerPicker";

const item = (over: Partial<PickerItem> = {}): PickerItem => ({
  id: over.id ?? "a",
  question: "what is a closure",
  answer: "A closure is a function that remembers its scope.",
  marked: false,
  ...over,
});

const items: PickerItem[] = [
  item({ id: "1" }),
  item({ id: "2", question: "why do we need indexes", answer: "Indexes make lookups fast, at the cost of writes.", marked: true }),
  item({ id: "3", question: "how does garbage collection work", answer: "It reclaims memory that is no longer reachable." }),
];

test("the search matches the question and the answer text", () => {
  assert.deepEqual(filterAnswers(items, "closure", false).map((i) => i.id), ["1"]);
  assert.deepEqual(filterAnswers(items, "indexes", false).map((i) => i.id), ["2"]);
  // A word that only appears in an answer finds that answer.
  assert.deepEqual(filterAnswers(items, "reachable", false).map((i) => i.id), ["3"]);
  assert.deepEqual(filterAnswers(items, "CLOSURE", false).map((i) => i.id), ["1"], "case does not matter");
});

test("every word of the search must match", () => {
  assert.deepEqual(filterAnswers(items, "indexes fast", false).map((i) => i.id), ["2"]);
  assert.deepEqual(filterAnswers(items, "indexes closure", false), []);
  assert.equal(matchesQuery(items[0], "   "), true);
});

test("an empty search shows everything, marked-only shows the marked ones", () => {
  assert.equal(filterAnswers(items, "", false).length, 3);
  assert.deepEqual(filterAnswers(items, "", true).map((i) => i.id), ["2"]);
  assert.deepEqual(filterAnswers(items, "the", true).map((i) => i.id), ["2"]);
  assert.deepEqual(filterAnswers(items, "closure", true), []);
});

test("at most ten answers can be marked", () => {
  assert.equal(MAX_MARKS, 10);
  assert.equal(canMark(items), true);
  const nine = Array.from({ length: 9 }, (_, i) => item({ id: `m${i}`, marked: true }));
  assert.equal(canMark(nine), true);
  const ten = [...nine, item({ id: "m9", marked: true })];
  assert.equal(canMark(ten), false);
});

test("the snippet is one plain line with code folded away", () => {
  assert.equal(answerSnippet("## Key steps\n- Use a **hash map**\n\n```python\nx = 1\n```"), "Key steps - Use a hash map [code]");
  const long = answerSnippet("word ".repeat(60));
  assert.ok(long.length <= 110 && long.endsWith("…"));
  assert.equal(answerSnippet(""), "");
});
