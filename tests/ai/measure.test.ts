// Timing models: every listed model is asked, a second round keeps the faster
// reply, a model that stopped answering is reported, and a stop is immediate.
//
// The real measure.ts runs; only the provider objects are replaced with stubs.
import test from "node:test";
import assert from "node:assert/strict";
import { providers, type ProviderName } from "../../src/lib/ai";
import { MAX_MODELS, measureModelSpeed, measureModels, measureProviderModels } from "../../src/lib/ai/measure";
import { ApiError, type AIProvider, type AIRequestOptions } from "../../src/lib/ai/types";

const ALL: ProviderName[] = ["groq", "gemini", "openrouter", "nvidia", "openai", "anthropic", "grok"];
const original = { ...providers };
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

interface Behaviour {
  /** Milliseconds before the first token. */
  delayMs?: number;
  /** The request fails with this HTTP status instead of answering. */
  status?: number;
  /** The request never answers and ignores the signal. */
  hang?: boolean;
}

class Stub implements AIProvider {
  name = "stub";
  calls: string[] = [];
  constructor(private readonly behave: (model: string, attempt: number) => Behaviour) {}
  listModels(): string[] {
    return [];
  }
  async *streamSolution(options: AIRequestOptions): AsyncGenerator<string> {
    this.calls.push(options.model);
    const b = this.behave(options.model, this.calls.length);
    if (b.hang) {
      // A provider that never answers and never notices `signal`.
      await new Promise(() => {});
    }
    if (b.delayMs) await sleep(b.delayMs);
    if (b.status !== undefined) throw new ApiError(`stub error ${b.status}`, b.status, "stub");
    yield "ok";
  }
}

function install(stub: Stub): void {
  for (const name of ALL) (providers as Record<string, AIProvider>)[name] = stub;
}
function restore(): void {
  for (const name of ALL) (providers as Record<string, AIProvider>)[name] = original[name];
}

test.afterEach(() => restore());

test("every listed model is timed, not only the first eight", async () => {
  const models = Array.from({ length: 16 }, (_, i) => `m${i}`);
  const stub = new Stub(() => ({}));
  install(stub);
  const result = await measureModels("groq", "k", models, { gapMs: 0 });
  assert.equal(Object.keys(result.speed).length, 16);
  assert.deepEqual(result.answered, models);
  assert.deepEqual(result.failed, []);
  assert.equal(result.total, 16);
  assert.equal(result.done, 16);
  assert.equal(result.aborted, false);
});

test("the safety cap still bounds a very long list", async () => {
  const models = Array.from({ length: MAX_MODELS + 6 }, (_, i) => `m${i}`);
  const stub = new Stub(() => ({}));
  install(stub);
  const result = await measureModels("groq", "k", models, { gapMs: 0 });
  assert.equal(stub.calls.length, MAX_MODELS);
  assert.equal(result.total, MAX_MODELS);
  assert.deepEqual(result.attempted, models.slice(0, MAX_MODELS));
});

test("a second round keeps the faster reply", async () => {
  // The first request to a model is slow (a cold start); the second is not.
  const stub = new Stub((_model, attempt) => ({ delayMs: attempt === 1 ? 70 : 5 }));
  install(stub);
  const result = await measureModels("groq", "k", ["m"], { rounds: 2, gapMs: 0 });
  assert.equal(stub.calls.length, 2);
  assert.ok(result.speed["groq:m"] < 40, `kept the slow reply: ${result.speed["groq:m"]} ms`);
});

test("a model that stopped answering is reported, but only when a sibling answered", async () => {
  const stub = new Stub((model) => (model === "dead" ? { status: 404 } : {}));
  install(stub);
  const result = await measureModels("groq", "k", ["alive", "dead"], { gapMs: 0 });
  assert.deepEqual(result.answered, ["alive"]);
  assert.deepEqual(result.failed, ["dead"]);
  assert.deepEqual(result.attempted, ["alive", "dead"]);
});

test("when nothing answers, no single model is blamed", async () => {
  const stub = new Stub(() => ({ status: 503 }));
  install(stub);
  const result = await measureModels("groq", "k", ["a", "b"], { gapMs: 0 });
  assert.deepEqual(result.answered, []);
  assert.deepEqual(result.failed, []);
  assert.deepEqual(result.attempted, ["a", "b"]);
});

test("a stop is immediate and leaves the rest untested", async () => {
  const stub = new Stub(() => ({}));
  install(stub);
  const ctrl = new AbortController();
  const result = await measureModels("groq", "k", ["a", "b", "c"], {
    gapMs: 0,
    signal: ctrl.signal,
    onProgress: (done) => { if (done === 1) ctrl.abort(); },
  });
  assert.equal(result.aborted, true);
  assert.deepEqual(result.attempted, ["a"]);
  assert.equal(result.done, 1);
  assert.equal(stub.calls.length, 1);
});

test("progress counts every request", async () => {
  install(new Stub(() => ({})));
  const seen: number[] = [];
  const result = await measureModels("groq", "k", ["a", "b"], {
    rounds: 2,
    gapMs: 0,
    onProgress: (done, total) => { seen.push(done); assert.equal(total, 4); },
  });
  assert.deepEqual(seen, [0, 1, 1, 2, 2, 3, 3, 4]);
  assert.equal(result.done, 4);
});

test("a provider that ignores the signal is still cut off by the timeout", async () => {
  install(new Stub(() => ({ hang: true })));
  const started = Date.now();
  const ms = await measureModelSpeed("groq", "k", "m", 50);
  assert.equal(ms, null);
  assert.ok(Date.now() - started < 1000, "the timeout did not end the measurement");
});

test("Stop ends a hung measurement at once", async () => {
  install(new Stub(() => ({ hang: true })));
  const ctrl = new AbortController();
  const started = Date.now();
  const pending = measureModelSpeed("groq", "k", "m", 8000, ctrl.signal);
  setTimeout(() => ctrl.abort(), 20);
  assert.equal(await pending, null);
  assert.ok(Date.now() - started < 1000, "the stop did not end the measurement");
});

test("an empty key or an empty list measures nothing", async () => {
  const stub = new Stub(() => ({}));
  install(stub);
  assert.deepEqual((await measureModels("groq", "  ", ["a"], { gapMs: 0 })).speed, {});
  assert.deepEqual((await measureModels("groq", "k", [], { gapMs: 0 })).speed, {});
  assert.equal(stub.calls.length, 0);
});

test("measureProviderModels returns only the models that answered", async () => {
  const stub = new Stub((model) => (model === "dead" ? { status: 429 } : { delayMs: 1 }));
  install(stub);
  const speed = await measureProviderModels("groq", "k", ["alive", "dead"]);
  assert.deepEqual(Object.keys(speed), ["groq:alive"]);
  assert.ok(speed["groq:alive"] >= 1);
});
