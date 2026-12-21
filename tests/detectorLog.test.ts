// The opt-in question-detector log: it only ever touches local storage, keeps
// the newest 200 verdicts, and blames the newest one for a Ctrl+0 that
// follows within ten seconds.
import test from "node:test";
import assert from "node:assert/strict";
import {
  MANUAL_WINDOW_MS,
  appendDetectorLog,
  clearDetectorLog,
  formatDetectorLog,
  markManualSend,
  readDetectorLog,
  type DetectorLogEntry,
} from "../src/lib/detectorLog";

class FakeStorage {
  private data = new Map<string, string>();
  get length() { return this.data.size; }
  key(i: number) { return Array.from(this.data.keys())[i] ?? null; }
  getItem(key: string) { return this.data.has(key) ? this.data.get(key)! : null; }
  setItem(key: string, value: string) { this.data.set(key, String(value)); }
  removeItem(key: string) { this.data.delete(key); }
  clear() { this.data.clear(); }
}

const store = new FakeStorage();
(globalThis as unknown as { localStorage: Storage }).localStorage = store as unknown as Storage;

function entry(at: number, text: string, isQuestion: boolean): Omit<DetectorLogEntry, "manual"> {
  return {
    at,
    text,
    isQuestion,
    confidence: isQuestion ? 0.92 : 0.1,
    reason: isQuestion ? "wh-inversion" : "statement",
    complete: true,
    afterAnswer: false,
    earlyInCall: false,
    asrConfidence: 0.9,
  };
}

test("verdicts are kept and read back", () => {
  clearDetectorLog();
  assert.deepEqual(readDetectorLog(), []);
  appendDetectorLog(entry(1000, "how would you design a rate limiter", true));
  appendDetectorLog(entry(2000, "let me share my screen", false));
  const log = readDetectorLog();
  assert.equal(log.length, 2);
  assert.equal(log[0].text, "how would you design a rate limiter");
  assert.equal(log[0].isQuestion, true);
  assert.equal(log[0].manual, false);
  assert.equal(log[1].reason, "statement");
});

test("only the newest 200 verdicts are kept", () => {
  clearDetectorLog();
  for (let i = 0; i < 230; i++) appendDetectorLog(entry(i, `sentence ${i}`, false));
  const log = readDetectorLog();
  assert.equal(log.length, 200);
  assert.equal(log[0].text, "sentence 30");
  assert.equal(log[199].text, "sentence 229");
});

test("Ctrl+0 marks the newest verdict inside the window, and only that one", () => {
  clearDetectorLog();
  appendDetectorLog(entry(1000, "first", false));
  appendDetectorLog(entry(6000, "second", false));
  // Too late for both: nothing is marked.
  markManualSend(6000 + MANUAL_WINDOW_MS + 1);
  assert.deepEqual(readDetectorLog().map((e) => e.manual), [false, false]);
  // Inside the window of the second one — and of the first, which must stay
  // unmarked because a newer verdict exists.
  markManualSend(6000 + 500);
  assert.deepEqual(readDetectorLog().map((e) => e.manual), [false, true]);
  // A second send does not move the mark to another entry.
  markManualSend(6000 + 600);
  assert.deepEqual(readDetectorLog().map((e) => e.manual), [false, true]);
  // With nothing logged, a send is simply ignored.
  clearDetectorLog();
  markManualSend(7000);
  assert.deepEqual(readDetectorLog(), []);
});

test("the log is plain text with the verdict and the correction", () => {
  clearDetectorLog();
  appendDetectorLog(entry(1000, "your notice period", false));
  markManualSend(1500);
  const text = formatDetectorLog(readDetectorLog());
  assert.match(text, /skip/);
  assert.match(text, /CTRL\+0/);
  assert.match(text, /your notice period/);
});

test("a damaged or missing log reads as empty", () => {
  store.setItem("cloakiq-detector-log", "{not json");
  assert.deepEqual(readDetectorLog(), []);
  store.setItem("cloakiq-detector-log", '{"a":1}');
  assert.deepEqual(readDetectorLog(), []);
  clearDetectorLog();
  assert.deepEqual(readDetectorLog(), []);
});
