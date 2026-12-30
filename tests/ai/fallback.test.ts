// Behaviour checks for streamWithFallback (src/lib/ai/index.ts).
//
// The real module is exercised; only the seven provider objects are replaced
// with stubs, so the candidate order, the vision rescue, the health memory,
// the toggle and the error handling are the production code paths.
import test from "node:test";
import assert from "node:assert/strict";
import {
  streamWithFallback,
  providers,
  AllProvidersFailedError,
  describeFailure,
  type FallbackEvent,
  type ProviderName,
} from "../../src/lib/ai";
import { ApiError, rateLimitError, type AIProvider, type AIRequestOptions } from "../../src/lib/ai/types";
import {
  clearUnhealthy,
  failureFingerprint,
  isUnhealthy,
  markUnhealthy,
  UNHEALTHY_WINDOW_MS,
} from "../../src/lib/ai/health";

interface StubOptions {
  models?: string[];
  /** Error thrown before any token (or, with failAfter, after the chunks). */
  fail?: () => Error;
  failAfter?: boolean;
  chunks?: string[];
  /** Called before each chunk is yielded (lets a test interleave assertions). */
  onChunk?: (chunk: string) => void | Promise<void>;
  /** Abort the request's user signal before yielding the first chunk. */
  cancelOnStart?: () => void;
}

class StubProvider implements AIProvider {
  name: string;
  calls: { model: string; apiKey: string; hasImage: boolean }[] = [];
  opts: StubOptions;

  constructor(name: string, opts: StubOptions = {}) {
    this.name = name;
    this.opts = opts;
  }

  listModels(): string[] {
    // "chosen-model" is listed (last, so stand-ins still use the first
    // model): the primary keeps its chosen model only while the provider
    // lists it — see primaryModel in src/lib/ai/index.ts.
    return this.opts.models ?? [`${this.name}-first`, "chosen-model"];
  }

  async *streamSolution(options: AIRequestOptions): AsyncGenerator<string> {
    this.calls.push({
      model: options.model,
      apiKey: options.apiKey,
      hasImage: !!options.base64Image,
    });
    if (this.opts.cancelOnStart) {
      // What a real fetch does when the caller's controller aborts mid-flight.
      this.opts.cancelOnStart();
      const err = new Error("The operation was aborted");
      err.name = "AbortError";
      throw err;
    }
    const err = this.opts.fail?.();
    if (err && !this.opts.failAfter) throw err;
    for (const chunk of this.opts.chunks ?? [`${this.name}-answer`]) {
      await this.opts.onChunk?.(chunk);
      yield chunk;
    }
    if (err && this.opts.failAfter) throw err;
  }
}

const ALL: ProviderName[] = ["groq", "gemini", "openrouter", "nvidia", "openai", "anthropic", "grok"];
const original = { ...providers };

function install(stubs: Partial<Record<ProviderName, StubProvider>>): void {
  for (const name of ALL) {
    (providers as Record<string, AIProvider>)[name] =
      stubs[name] ?? new StubProvider(name, { fail: () => new Error(`${name} should not be called`) });
  }
}

function restore(): void {
  for (const name of ALL) (providers as Record<string, AIProvider>)[name] = original[name];
  clearUnhealthy();
}

function request(extra: Partial<AIRequestOptions> = {}): AIRequestOptions {
  return { prompt: "Q", model: "chosen-model", apiKey: "", maxTokens: 600, ...extra };
}

async function collect(
  primary: ProviderName,
  opts: AIRequestOptions,
  keys: Record<string, string>,
  enabled: boolean,
  events: FallbackEvent[] = [],
): Promise<string> {
  let out = "";
  for await (const chunk of streamWithFallback(primary, opts, keys, enabled, (e) => events.push(e))) {
    out += chunk;
  }
  return out;
}

const abortError = (name = "AbortError"): Error => {
  const e = new Error(name === "TimeoutError" ? "The operation timed out" : "The operation was aborted");
  e.name = name;
  return e;
};

test.beforeEach(() => clearUnhealthy());

test("1. a 429 on the chosen provider switches to the next configured provider", async () => {
  const groq = new StubProvider("groq", { fail: () => rateLimitError("Groq API error: 429 rate limit", 429, "groq") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const events: FallbackEvent[] = [];
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, events);
    assert.equal(out, "gemini-answer");
    assert.equal(events.length, 1);
    assert.deepEqual(
      { from: events[0].from, to: events[0].to, reason: events[0].reason, status: events[0].status },
      { from: "groq", to: "gemini", reason: "quota", status: 429 },
    );
    assert.equal(describeFailure(events[0]), "Groq hit a rate limit");
  } finally {
    restore();
  }
});

test("2. a 500 server error switches too, and the notice says why", async () => {
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq API error: 500 internal", 500, "groq") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const events: FallbackEvent[] = [];
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, events);
    assert.equal(out, "gemini-answer");
    assert.equal(events[0].reason, "error");
    assert.equal(events[0].status, 500);
    assert.equal(describeFailure(events[0]), "Groq error 500");
  } finally {
    restore();
  }
});

test("3. a 401 invalid key switches", async () => {
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq API error: Invalid API Key", 401, "groq") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true);
    assert.equal(out, "gemini-answer");
  } finally {
    restore();
  }
});

test("4. a network failure switches", async () => {
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq could not be reached — check your internet connection.", 0, "groq") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const events: FallbackEvent[] = [];
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, events);
    assert.equal(out, "gemini-answer");
    assert.equal(describeFailure(events[0]), "Groq could not be reached");
  } finally {
    restore();
  }
});

test("5. a 404 model-not-found switches", async () => {
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq API error: model does not exist", 404, "groq") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true);
    assert.equal(out, "gemini-answer");
  } finally {
    restore();
  }
});

test("6. a request timeout switches (only a user cancel is exempt)", async () => {
  const groq = new StubProvider("groq", { fail: () => abortError("TimeoutError") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true);
    assert.equal(out, "gemini-answer");
  } finally {
    restore();
  }
});

test("7. a user cancel is never retried elsewhere", async () => {
  const ctrl = new AbortController();
  ctrl.abort();
  const groq = new StubProvider("groq", { fail: () => abortError() });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await assert.rejects(
      collect("groq", request({ userSignal: ctrl.signal }), { groq: "k1", gemini: "k2" }, true),
      /aborted/,
    );
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("8. an error after the first token never restarts the answer", async () => {
  const groq = new StubProvider("groq", {
    chunks: ["a"],
    fail: () => rateLimitError("Groq API error: 429 mid-stream"),
    failAfter: true,
  });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    let out = "";
    await assert.rejects(async () => {
      for await (const chunk of streamWithFallback("groq", request(), { groq: "k1", gemini: "k2" }, true)) {
        out += chunk;
      }
    }, /mid-stream/);
    assert.equal(out, "a");
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("9. when every provider fails the first cause is shown and the rest are listed", async () => {
  install({
    groq: new StubProvider("groq", { fail: () => new ApiError("Groq API error: 500 first", 500, "groq") }),
    gemini: new StubProvider("gemini", { fail: () => rateLimitError("Gemini API error: 429 second") }),
    openai: new StubProvider("openai", { fail: () => new ApiError("OpenAI API error: 401 invalid key", 401, "openai") }),
  });
  try {
    let thrown: unknown;
    try {
      await collect("groq", request(), { groq: "k1", gemini: "k2", openai: "k3" }, true);
    } catch (err) {
      thrown = err;
    }
    assert.ok(thrown instanceof AllProvidersFailedError);
    const lines = (thrown as Error).message.split("\n");
    assert.equal(lines[0], "Groq API error: 500 first");
    assert.match(lines[1], /Also tried — gemini: Gemini API error: 429 second · openai: OpenAI API error: 401 invalid key/);
    assert.equal(lines.length, 2);
  } finally {
    restore();
  }
});

test("10. with the auto-switch toggle off a 500 on the primary does not switch", async () => {
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq API error: 500", 500, "groq") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await assert.rejects(collect("groq", request(), { groq: "k1", gemini: "k2" }, false), /Groq API error: 500/);
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("11. with the toggle off a screenshot still triggers the vision rescue", async () => {
  const groq = new StubProvider("groq");
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const events: FallbackEvent[] = [];
    const out = await collect(
      "groq",
      request({ base64Image: "data:image/jpeg;base64,AAA" }),
      { groq: "k1", gemini: "k2" },
      false,
      events,
    );
    assert.equal(out, "gemini-answer");
    assert.deepEqual(events, [{ from: "groq", to: "gemini", reason: "vision" }]);
    assert.equal(groq.calls.length, 0);
  } finally {
    restore();
  }
});

test("12. with only one key configured the provider's own error is shown, plus a hint", async () => {
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq API error: 500", 500, "groq") });
  install({ groq });
  try {
    let thrown: unknown;
    try {
      await collect("groq", request(), { groq: "k1" }, true);
    } catch (err) {
      thrown = err;
    }
    assert.ok(thrown instanceof AllProvidersFailedError);
    const lines = (thrown as Error).message.split("\n");
    assert.equal(lines[0], "Groq API error: 500");
    assert.match(lines[1], /No other provider is configured/);
  } finally {
    restore();
  }
});

test("13. a chain of three failures ends on the third provider and every hop is reported", async () => {
  const order: string[] = [];
  install({
    groq: new StubProvider("groq", { fail: () => new ApiError("Groq API error: 500", 500, "groq") }),
    gemini: new StubProvider("gemini", {
      fail: () => rateLimitError("Gemini API error: 429"),
      onChunk: () => { order.push("gemini"); },
    }),
    openrouter: new StubProvider("openrouter", { fail: () => new ApiError("OpenRouter API error: 502", 502, "openrouter") }),
    openai: new StubProvider("openai", { chunks: ["openai-", "answer"] }),
  });
  try {
    const events: FallbackEvent[] = [];
    const out = await collect(
      "groq",
      request(),
      { groq: "k1", gemini: "k2", openrouter: "k3", openai: "k4" },
      true,
      events,
    );
    assert.equal(out, "openai-answer");
    assert.deepEqual(events.map((e) => `${e.from}>${e.to}:${e.reason}`), [
      "groq>gemini:error",
      "gemini>openrouter:quota",
      "openrouter>openai:error",
    ]);
  } finally {
    restore();
  }
});

test("14. the notice arrives when the next provider is chosen, before its first token", async () => {
  const events: FallbackEvent[] = [];
  let sawNoticeDuringStream = false;
  const groq = new StubProvider("groq", { fail: () => rateLimitError("Groq API error: 429") });
  const gemini = new StubProvider("gemini", {
    chunks: ["x", "y"],
    onChunk: () => {
      if (events.length > 0) sawNoticeDuringStream = true;
    },
  });
  install({ groq, gemini });
  try {
    await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, events);
    assert.equal(events.length, 1);
    assert.equal(sawNoticeDuringStream, true);
  } finally {
    restore();
  }
});

test("15. a user cancel during the fallback stream stops the chain", async () => {
  const ctrl = new AbortController();
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq API error: 500", 500, "groq") });
  const gemini = new StubProvider("gemini", { cancelOnStart: () => ctrl.abort() });
  const openai = new StubProvider("openai");
  install({ groq, gemini, openai });
  try {
    await assert.rejects(
      collect("groq", request({ userSignal: ctrl.signal }), { groq: "k1", gemini: "k2", openai: "k3" }, true),
      /aborted/,
    );
    assert.equal(gemini.calls.length, 1);
    assert.equal(openai.calls.length, 0);
  } finally {
    restore();
  }
});

test("16. a provider that failed with 401 is skipped on the next call", async () => {
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq API error: Invalid API Key", 401, "groq") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const keys = { groq: "bad-key", gemini: "k2" };
    assert.equal(await collect("groq", request(), keys, true), "gemini-answer");
    assert.equal(groq.calls.length, 1);

    groq.opts = {};
    assert.equal(await collect("groq", request(), keys, true), "gemini-answer");
    assert.equal(groq.calls.length, 1, "the unhealthy provider must not be tried first again");
    assert.equal(gemini.calls.length, 2);
  } finally {
    restore();
  }
});

test("17. ... and is used again as soon as its key changes", async () => {
  const groq = new StubProvider("groq", { fail: () => new ApiError("Groq API error: Invalid API Key", 401, "groq") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await collect("groq", request(), { groq: "bad-key", gemini: "k2" }, true);
    groq.opts = {};
    const out = await collect("groq", request(), { groq: "new-key", gemini: "k2" }, true);
    assert.equal(out, "groq-answer");
    assert.equal(groq.calls.length, 2);
  } finally {
    restore();
  }
});

test("18. a quota or server error does not make a provider unhealthy", async () => {
  const groq = new StubProvider("groq", { fail: () => rateLimitError("Groq API error: 429") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const keys = { groq: "k1", gemini: "k2" };
    await collect("groq", request(), keys, true);
    groq.opts = {};
    const out = await collect("groq", request(), keys, true);
    assert.equal(out, "groq-answer");
    assert.equal(groq.calls.length, 2, "a temporary failure must not sideline the chosen provider");
  } finally {
    restore();
  }
});

test("19. the chosen provider keeps its model; a stand-in uses its own first model", async () => {
  const groq = new StubProvider("groq", { fail: () => rateLimitError("Groq API error: 429") });
  const gemini = new StubProvider("gemini", { models: ["gemini-3.6-flash", "gemini-3.8-flash"] });
  install({ groq, gemini });
  try {
    await collect("groq", request(), { groq: "k1", gemini: "k2" }, true);
    assert.equal(groq.calls[0].model, "chosen-model");
    assert.equal(gemini.calls[0].model, "gemini-3.6-flash");
    assert.equal(gemini.calls[0].apiKey, "k2");
  } finally {
    restore();
  }
});

test("19b. a chosen model the provider no longer lists is replaced by its stand-in model", async () => {
  const gemini = new StubProvider("gemini", { models: ["gemini-3.6-flash", "gemini-3.8-flash"] });
  install({ gemini });
  try {
    await collect("gemini", request({ model: "gemini-retired" }), { gemini: "k2" }, true);
    assert.equal(gemini.calls[0].model, "gemini-3.6-flash");
  } finally {
    restore();
  }
});

test("20. only providers with a key are tried", async () => {
  const groq = new StubProvider("groq", { fail: () => rateLimitError("Groq API error: 429") });
  const gemini = new StubProvider("gemini");
  const openai = new StubProvider("openai");
  install({ groq, gemini, openai });
  try {
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2", openai: "  " }, true);
    assert.equal(out, "gemini-answer");
    assert.equal(openai.calls.length, 0);
  } finally {
    restore();
  }
});

test("21. with a screenshot every vision-capable provider is tried before a blind one", async () => {
  const groq = new StubProvider("groq"); // blind, chosen
  const nvidia = new StubProvider("nvidia"); // blind
  const gemini = new StubProvider("gemini");
  const openrouter = new StubProvider("openrouter");
  const openai = new StubProvider("openai", { chunks: ["openai-answer"] });
  install({ groq, nvidia, gemini, openrouter, openai });
  try {
    const events: FallbackEvent[] = [];
    const out = await collect(
      "groq",
      request({ base64Image: "data:image/jpeg;base64,AAA" }),
      { groq: "k1", nvidia: "k2", gemini: "k3", openrouter: "k4", openai: "k5" },
      true,
      events,
    );
    // Order: gemini, openrouter, openai (vision) then groq, nvidia (blind).
    assert.equal(out, "gemini-answer");
    assert.equal(events.length, 1);
    assert.equal(events[0].reason, "vision");

    // Make the first two vision providers fail: the third vision provider must
    // be tried before the blind primary.
    gemini.opts = { fail: () => new ApiError("Gemini API error: 500", 500, "gemini") };
    openrouter.opts = { fail: () => new ApiError("OpenRouter API error: 500", 500, "openrouter") };
    const events2: FallbackEvent[] = [];
    const out2 = await collect(
      "groq",
      request({ base64Image: "data:image/jpeg;base64,AAA" }),
      { groq: "k1", nvidia: "k2", gemini: "k3", openrouter: "k4", openai: "k5" },
      true,
      events2,
    );
    assert.equal(out2, "openai-answer");
    assert.deepEqual(events2.map((e) => `${e.from}>${e.to}`), [
      "groq>gemini",
      "gemini>openrouter",
      "openrouter>openai",
    ]);
    assert.equal(groq.calls.length, 0, "the blind chosen provider must not be tried while a vision provider can answer");
    assert.equal(nvidia.calls.length, 0);
    assert.equal(openai.calls[0].model, "openai-first", "a stand-in uses its own first model");
  } finally {
    restore();
  }
});

test("22. no duplicate text: an error after three tokens never restarts", async () => {
  const groq = new StubProvider("groq", {
    chunks: ["one ", "two ", "three"],
    fail: () => new ApiError("Groq API error: 500 mid-stream", 500, "groq"),
    failAfter: true,
  });
  const gemini = new StubProvider("gemini", { chunks: ["one ", "two ", "three"] });
  install({ groq, gemini });
  try {
    let out = "";
    await assert.rejects(async () => {
      for await (const chunk of streamWithFallback("groq", request(), { groq: "k1", gemini: "k2" }, true)) {
        out += chunk;
      }
    }, /mid-stream/);
    assert.equal(out, "one two three");
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("health memory: sticky statuses expire after ten minutes or when key/model change", () => {
  const fp = failureFingerprint("key-1", "model-a");
  const t0 = 1_000_000;
  markUnhealthy("groq", fp, t0);
  assert.equal(isUnhealthy("groq", fp, t0 + 1000), true);
  assert.equal(isUnhealthy("groq", fp, t0 + UNHEALTHY_WINDOW_MS - 1), true);
  assert.equal(isUnhealthy("groq", fp, t0 + UNHEALTHY_WINDOW_MS), false, "expires after ten minutes");
  assert.equal(isUnhealthy("groq", failureFingerprint("key-2", "model-a"), t0), false, "a new key clears it");
  markUnhealthy("gemini", fp, t0);
  assert.equal(isUnhealthy("gemini", failureFingerprint("key-1", "model-b"), t0), false, "a new model clears it");
  assert.equal(isUnhealthy("openai", fp, t0), false, "other providers are unaffected");
});
