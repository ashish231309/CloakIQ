// When auto-switch is on, the fallback candidates are ordered by measured
// first-token time, then by health. The real candidateOrder /
// streamWithFallback run; only the provider objects are stubs.
import test from "node:test";
import assert from "node:assert/strict";
import { candidateOrder, providers, standInModel, streamWithFallback, type ProviderName } from "../../src/lib/ai";
import { ApiError, type AIProvider, type AIRequestOptions } from "../../src/lib/ai/types";
import { clearUnhealthy, failureFingerprint, markUnhealthy } from "../../src/lib/ai/health";

const ALL: ProviderName[] = ["groq", "gemini", "openrouter", "nvidia", "openai", "anthropic", "grok"];
const original = { ...providers };

class Stub implements AIProvider {
  name: string;
  models: string[];
  calls = 0;
  // "chosen-model" listed last: the primary keeps it (see primaryModel in
    // src/lib/ai/index.ts) while stand-ins still use the first two models.
    constructor(name: string, models = [`${name}-first`, `${name}-second`, "chosen-model"]) {
    this.name = name;
    this.models = models;
  }
  listModels(): string[] {
    return this.models;
  }
  async *streamSolution(_options: AIRequestOptions): AsyncGenerator<string> {
    this.calls += 1;
    throw new Error(`${this.name} should not be called`);
  }
}

function install(): Record<ProviderName, Stub> {
  const stubs = {} as Record<ProviderName, Stub>;
  for (const name of ALL) {
    stubs[name] = new Stub(name);
    (providers as Record<string, AIProvider>)[name] = stubs[name];
  }
  return stubs;
}

function restore(): void {
  for (const name of ALL) (providers as Record<string, AIProvider>)[name] = original[name];
  clearUnhealthy();
}

const request = (extra: Partial<AIRequestOptions> = {}): AIRequestOptions => ({
  prompt: "Q", model: "chosen-model", apiKey: "", maxTokens: 600, ...extra,
});
const ALL_KEYS: Record<string, string> = Object.fromEntries(ALL.map((n) => [n, `key-${n}`]));

test.beforeEach(() => install());
test.afterEach(() => restore());

test("stand-ins are ordered by measured first-token time, fastest first", () => {
  const speed = { "gemini:gemini-first": 900, "groq:groq-first": 300, "openrouter:openrouter-first": 600 };
  const order = candidateOrder("anthropic", request(), ALL_KEYS, true, speed);
  assert.deepEqual(order.slice(0, 4), ["anthropic", "groq", "openrouter", "gemini"]);
});

test("the model the stand-in would actually use decides its speed", () => {
  // Groq's lite model is fast, but a fallback uses its first listed model.
  const speed = { "groq:groq-first": 2000, "groq:groq-second": 100, "gemini:gemini-first": 1500 };
  const order = candidateOrder("anthropic", request(), ALL_KEYS, true, speed);
  assert.deepEqual(order.slice(0, 3), ["anthropic", "gemini", "groq"]);
});

test("without a measurement for that model, the provider's fastest measured model counts", () => {
  const speed = { "groq:groq-second": 400, "gemini:gemini-first": 1000 };
  const order = candidateOrder("anthropic", request(), ALL_KEYS, true, speed);
  assert.deepEqual(order.slice(0, 3), ["anthropic", "groq", "gemini"]);
});

test("unmeasured providers go after the measured ones and keep the default order", () => {
  const speed = { "grok:grok-first": 700 };
  const order = candidateOrder("anthropic", request(), ALL_KEYS, true, speed);
  assert.deepEqual(order, ["anthropic", "grok", "gemini", "groq", "openrouter", "nvidia", "openai"]);
});

test("the chosen provider stays first even when it is the slowest", () => {
  const speed = { "anthropic:chosen-model": 5000, "groq:groq-first": 200 };
  assert.equal(candidateOrder("anthropic", request(), ALL_KEYS, true, speed)[0], "anthropic");
});

test("health comes before speed", () => {
  markUnhealthy("groq", failureFingerprint("key-groq", "groq-first"));
  const speed = { "groq:groq-first": 200, "gemini:gemini-first": 900 };
  const order = candidateOrder("anthropic", request(), ALL_KEYS, true, speed);
  // The healthy stand-ins keep their speed order; the sick one is a last resort.
  assert.deepEqual(order.slice(0, 3), ["anthropic", "gemini", "openrouter"]);
  assert.equal(order[order.length - 1], "groq");
});

test("a screenshot keeps the seeing providers ahead of the blind ones, however fast", () => {
  const speed = { "groq:groq-first": 100, "nvidia:nvidia-first": 120, "gemini:gemini-first": 900 };
  const order = candidateOrder("anthropic", request({ base64Image: "img" }), ALL_KEYS, true, speed);
  assert.deepEqual(order.slice(0, 5), ["anthropic", "gemini", "openrouter", "openai", "grok"]);
  assert.deepEqual(order.slice(-2), ["groq", "nvidia"]);
});

test("with auto-switch off there are no stand-ins, and speed changes nothing", () => {
  const speed = { "groq:groq-first": 100 };
  assert.deepEqual(candidateOrder("anthropic", request(), ALL_KEYS, false, speed), ["anthropic"]);
  // The vision rescue still applies to a screenshot-blind chosen provider.
  const blind = candidateOrder("groq", request({ base64Image: "img" }), ALL_KEYS, false, speed);
  assert.equal(blind[0], "gemini");
  assert.ok(!blind.includes("nvidia"));
});

test("after the chosen provider fails, the fastest configured provider answers", async () => {
  const stubs = install();
  const tried: ProviderName[] = [];
  for (const name of ALL) {
    stubs[name].streamSolution = async function* (): AsyncGenerator<string> {
      tried.push(name);
      if (name === "anthropic") throw new Error("chosen provider is down");
      yield `${name}-answer`;
    };
  }
  const speed = { "gemini:gemini-first": 900, "groq:groq-first": 300, "openrouter:openrouter-first": 600 };
  let out = "";
  for await (const chunk of streamWithFallback("anthropic", request(), ALL_KEYS, true, undefined, speed)) out += chunk;
  // Groq is the fastest measured stand-in, so it is the one that answers —
  // not Gemini, which comes first in the default order.
  assert.deepEqual(tried, ["anthropic", "groq"]);
  assert.equal(out, "groq-answer");
});

// ── Which model a stand-in answers with ──────────────────────────────────────

/** Every provider fails except the ones named; the model each was asked for is recorded. */
function recordAttempts(failing: ProviderName): { used: { provider: ProviderName; model: string }[]; stubs: Record<ProviderName, Stub> } {
  const stubs = install();
  const used: { provider: ProviderName; model: string }[] = [];
  for (const name of ALL) {
    stubs[name].streamSolution = async function* (options): AsyncGenerator<string> {
      used.push({ provider: name, model: options.model });
      if (name === failing) throw new Error("chosen provider is down");
      yield `${name}-answer`;
    };
  }
  return { used, stubs };
}

test("a stand-in answers with its fastest recently measured model", async () => {
  const { used } = recordAttempts("anthropic");
  const now = Date.now();
  const speed = { "gemini:gemini-first": 900, "groq:groq-first": 2000, "groq:groq-second": 300 };
  const at = { "gemini:gemini-first": now, "groq:groq-first": now, "groq:groq-second": now };
  let out = "";
  for await (const chunk of streamWithFallback("anthropic", request(), ALL_KEYS, true, undefined, speed, undefined, at)) out += chunk;
  // Groq's second model is the fastest one it would actually use, so Groq is
  // tried first and answers with that model — not with its first listed one.
  assert.deepEqual(used, [
    { provider: "anthropic", model: "chosen-model" },
    { provider: "groq", model: "groq-second" },
  ]);
  assert.equal(out, "groq-answer");
});

test("an old measurement does not change the model a stand-in uses", async () => {
  const { used } = recordAttempts("anthropic");
  const old = Date.now() - 30 * 24 * 60 * 60 * 1000;
  const speed = { "gemini:gemini-first": 900, "groq:groq-first": 2000, "groq:groq-second": 300 };
  const at = { "gemini:gemini-first": old, "groq:groq-first": old, "groq:groq-second": old };
  for await (const _chunk of streamWithFallback("anthropic", request(), ALL_KEYS, true, undefined, speed, undefined, at)) { /* drain */ }
  assert.deepEqual(used, [
    { provider: "anthropic", model: "chosen-model" },
    { provider: "gemini", model: "gemini-first" },
  ]);
});

test("a measurement without a date does not change the model a stand-in uses", async () => {
  const { used } = recordAttempts("anthropic");
  const speed = { "gemini:gemini-first": 900, "groq:groq-first": 2000, "groq:groq-second": 300 };
  for await (const _chunk of streamWithFallback("anthropic", request(), ALL_KEYS, true, undefined, speed)) { /* drain */ }
  assert.deepEqual(used[1], { provider: "gemini", model: "gemini-first" });
});

test("a screenshot keeps the first listed model, the one known to accept images", async () => {
  const { used } = recordAttempts("anthropic");
  const now = Date.now();
  const speed = { "gemini:gemini-first": 900, "gemini:gemini-second": 100 };
  const at = { "gemini:gemini-first": now, "gemini:gemini-second": now };
  for await (const _chunk of streamWithFallback("anthropic", request({ base64Image: "img" }), ALL_KEYS, true, undefined, speed, undefined, at)) { /* drain */ }
  assert.deepEqual(used[1], { provider: "gemini", model: "gemini-first" });
});

test("a stand-in that fails on its fastest model is remembered by that model", async () => {
  // The health memory is keyed by key + model: a 404 on the model the
  // stand-in actually used must make that pair the one that is skipped.
  const stubs = install();
  const tried: string[] = [];
  for (const name of ALL) {
    stubs[name].streamSolution = async function* (options): AsyncGenerator<string> {
      tried.push(`${name}:${options.model}`);
      if (name === "anthropic") throw new Error("chosen provider is down");
      if (name === "groq") throw new ApiError("model gone", 404, "groq");
      yield `${name}-answer`;
    };
  }
  const now = Date.now();
  const speed = { "groq:groq-first": 2000, "groq:groq-second": 300, "gemini:gemini-first": 900 };
  const at = { "groq:groq-first": now, "groq:groq-second": now, "gemini:gemini-first": now };
  const run = async () => {
    let out = "";
    for await (const chunk of streamWithFallback("anthropic", request(), ALL_KEYS, true, undefined, speed, undefined, at)) out += chunk;
    return out;
  };
  assert.equal(await run(), "gemini-answer");
  assert.deepEqual(tried, ["anthropic:chosen-model", "groq:groq-second", "gemini:gemini-first"]);
  // Second call: Groq's doomed request is skipped, and only its first model
  // (a different pair) would make it eligible again.
  tried.length = 0;
  assert.equal(await run(), "gemini-answer");
  assert.deepEqual(tried, ["anthropic:chosen-model", "gemini:gemini-first"]);
});

test("standInModel: no measurement, an image, a stale or an undated one all keep the first model", () => {
  const now = Date.now();
  const speed = { "groq:groq-first": 2000, "groq:groq-second": 300 };
  const at = { "groq:groq-first": now, "groq:groq-second": now };
  assert.equal(standInModel("groq"), "groq-first");
  assert.equal(standInModel("groq", speed), "groq-first");
  assert.equal(standInModel("groq", speed, at), "groq-second");
  assert.equal(standInModel("groq", speed, at, true), "groq-first");
  assert.equal(standInModel("groq", speed, { "groq:groq-second": now - 8 * 24 * 60 * 60 * 1000 }), "groq-first");
});

test("standInModel: a lite model is never the one a stand-in uses", () => {
  // The real Gemini provider and the real quality table.
  restore();
  const now = Date.now();
  const speed = { "gemini:gemini-3.6-flash": 900, "gemini:gemini-3.8-flash": 1100, "gemini:gemini-3.1-flash-lite": 200 };
  const at = { "gemini:gemini-3.6-flash": now, "gemini:gemini-3.8-flash": now, "gemini:gemini-3.1-flash-lite": now };
  assert.equal(standInModel("gemini", speed, at), "gemini-3.6-flash");
});
