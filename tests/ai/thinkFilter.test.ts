// Reasoning models served through OpenAI-shaped gateways (Nemotron,
// DeepSeek, GLM, Qwen thinking modes, …) often put their chain-of-thought
// in the answer text itself, wrapped in <think>…</think>. That is the
// model's working, never the reply: every provider passes its text through
// ThinkFilter before yielding. The Rust provider mirrors this filter
// (rust/crates/cloakiq-core/src/provider.rs, ThinkFilter) — keep the cases
// in step.
import test from "node:test";
import assert from "node:assert/strict";
import { stripThink, ThinkFilter } from "../../src/lib/ai/thinkFilter";

test("plain answers pass through untouched", () => {
  assert.equal(stripThink("The answer is 42."), "The answer is 42.");
  assert.equal(stripThink(""), "");
  assert.equal(stripThink("if (a < b) { go(); }"), "if (a < b) { go(); }");
  assert.equal(stripThink("<div>markup</div> stays"), "<div>markup</div> stays");
  assert.equal(stripThink("<thinkingx>not a think tag</thinkingx>"), "<thinkingx>not a think tag</thinkingx>");
});

test("a think block is removed, the text around it kept", () => {
  assert.equal(stripThink("<think>let me reason…</think>The answer is 42."), "The answer is 42.");
  assert.equal(stripThink("pre <think>mid</think> post"), "pre  post");
  assert.equal(stripThink("<think>only reasoning</think>"), "");
});

test("an unclosed think block is discarded whole", () => {
  assert.equal(stripThink("<think>reasoning with no answer"), "");
  assert.equal(stripThink("kept <think>reasoning with no close"), "kept ");
});

test("tag names match case-insensitively and may carry attributes", () => {
  assert.equal(stripThink("<THINK>x</Think>y"), "y");
  assert.equal(stripThink('<think type="deep">x</think>y'), "y");
  assert.equal(stripThink("<think >x</think >y"), "y");
});

test("the other reasoning tag spellings are stripped too", () => {
  assert.equal(stripThink("<thinking>x</thinking>y"), "y");
  assert.equal(stripThink("<reasoning>x</reasoning>y"), "y");
  assert.equal(stripThink("<thought>x</thought>y"), "y");
  assert.equal(stripThink("<antml:thinking>x</antml:thinking>y"), "y");
});

test("a stray closer outside a block is dropped", () => {
  assert.equal(stripThink("a</think>b"), "ab");
});

test("tags split across stream chunks are still caught", () => {
  const filter = new ThinkFilter();
  const out = [
    filter.push("<thi"),
    filter.push("nk>secret reasoning</thi"),
    filter.push("nk>The answer"),
    filter.flush(),
  ].join("");
  assert.equal(out, "The answer");
});

test("a '<' held at a chunk boundary is released by flush", () => {
  const filter = new ThinkFilter();
  assert.equal(filter.push("abc<"), "abc");
  assert.equal(filter.flush(), "<");
});

test("text inside a block across many chunks never leaks", () => {
  const filter = new ThinkFilter();
  let out = "";
  for (const piece of ["<think>", "one ", "two ", "</think>", "shown"]) {
    out += filter.push(piece);
  }
  out += filter.flush();
  assert.equal(out, "shown");
});
