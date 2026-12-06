// Behaviour checks for streamWithFallback (src/lib/ai/index.ts).
//
// The real module is exercised; only the seven provider objects are replaced
// with stubs, so the candidate order, the vision rescue, the toggle and the
// error handling are the production code paths.
import test from "node:test";
import assert from "node:assert/strict";
import {
  streamWithFallback,
  providers,
  type FallbackEvent,
  type ProviderName,
} from "../../src/lib/ai";
import { rateLimitError, type AIProvider, type AIRequestOptions } from "../../src/lib/ai/types";

interface StubOptions {
  models?: string[];
  /** Error thrown before any token (or, with failAfter, after the chunks). */
  fail?: () => Error;
  failAfter?: boolean;
  chunks?: string[];
  /** Called before each chunk is yielded (lets a test interleave assertions). */
  onChunk?: (chunk: string) => void | Promise<void>;
}

class StubProvider implements AIProvider {
  name: string;
  calls: { model: string; apiKey: string; hasImage: boolean }[] = [];
  private opts: StubOptions;

  constructor(name: string, opts: StubOptions = {}) {
    this.name = name;
    this.opts = opts;
  }

  listModels(): string[] {
    return this.opts.models ?? [`${this.name}-first`];
  }

  async *streamSolution(options: AIRequestOptions): AsyncGenerator<string> {
    this.calls.push({
      model: options.model,
      apiKey: options.apiKey,
      hasImage: !!options.base64Image,
    });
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

const abortError = (): Error => {
  const e = new Error("The operation was aborted");
  e.name = "AbortError";
  return e;
};

test("1. a 429 on the chosen provider switches to the next configured provider", async () => {
  const groq = new StubProvider("groq", { fail: () => rateLimitError("Groq API error: 429 rate limit") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const events: FallbackEvent[] = [];
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, events);
    assert.equal(out, "gemini-answer");
    assert.deepEqual(events, [{ from: "groq", to: "gemini", reason: "quota" }]);
    assert.equal(groq.calls.length, 1);
    assert.equal(gemini.calls.length, 1);
  } finally {
    restore();
  }
});

test("2. a 500 server error does not switch (today's behaviour)", async () => {
  const groq = new StubProvider("groq", { fail: () => new Error("Groq API error: 500 internal") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await assert.rejects(
      collect("groq", request(), { groq: "k1", gemini: "k2" }, true),
      /500 internal/,
    );
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("3. a 401 invalid key does not switch (today's behaviour)", async () => {
  const groq = new StubProvider("groq", { fail: () => new Error("Groq API error: Invalid API Key") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await assert.rejects(
      collect("groq", request(), { groq: "k1", gemini: "k2" }, true),
      /Invalid API Key/,
    );
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("4. a network failure does not switch (today's behaviour)", async () => {
  const groq = new StubProvider("groq", { fail: () => new TypeError("Failed to fetch") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await assert.rejects(
      collect("groq", request(), { groq: "k1", gemini: "k2" }, true),
      /Failed to fetch/,
    );
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("5. a 404 model-not-found does not switch (today's behaviour)", async () => {
  const groq = new StubProvider("groq", { fail: () => new Error("Groq API error: model does not exist") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await assert.rejects(
      collect("groq", request(), { groq: "k1", gemini: "k2" }, true),
      /model does not exist/,
    );
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("6. an error after text was already shown never restarts the answer", async () => {
  const groq = new StubProvider("groq", {
    chunks: ["a", "b", "c"],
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
    assert.equal(out, "abc");
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("7. when every provider fails the last error is thrown (the first cause is hidden today)", async () => {
  install({
    groq: new StubProvider("groq", { fail: () => rateLimitError("Groq API error: 429 first") }),
    gemini: new StubProvider("gemini", { fail: () => rateLimitError("Gemini API error: 429 second") }),
    openai: new StubProvider("openai", { fail: () => new Error("OpenAI API error: 401 invalid key") }),
  });
  try {
    await assert.rejects(
      collect("groq", request(), { groq: "k1", gemini: "k2", openai: "k3" }, true),
      /OpenAI API error: 401 invalid key/,
    );
  } finally {
    restore();
  }
});

test("8. with the auto-switch toggle off nothing switches", async () => {
  const groq = new StubProvider("groq", { fail: () => rateLimitError("Groq API error: 429") });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await assert.rejects(collect("groq", request(), { groq: "k1", gemini: "k2" }, false), /429/);
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("9. a user abort is never retried elsewhere", async () => {
  const groq = new StubProvider("groq", { fail: () => abortError() });
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    await assert.rejects(collect("groq", request(), { groq: "k1", gemini: "k2" }, true), /aborted/);
    assert.equal(gemini.calls.length, 0);
  } finally {
    restore();
  }
});

test("10. a screenshot with a vision-blind provider is answered by a vision provider first", async () => {
  const groq = new StubProvider("groq");
  const gemini = new StubProvider("gemini");
  install({ groq, gemini });
  try {
    const events: FallbackEvent[] = [];
    const out = await collect(
      "groq",
      request({ base64Image: "data:image/jpeg;base64,AAA" }),
      { groq: "k1", gemini: "k2" },
      false, // the rescue is not a quota workaround: it applies with the toggle off
      events,
    );
    assert.equal(out, "gemini-answer");
    assert.deepEqual(events, [{ from: "groq", to: "gemini", reason: "vision" }]);
    assert.equal(groq.calls.length, 0);
  } finally {
    restore();
  }
});

test("11. the chosen provider keeps its model; a stand-in uses its own first model", async () => {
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

test("12. the fallback notice arrives only after the fallback stream has finished (today)", async () => {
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
    assert.equal(sawNoticeDuringStream, false);
  } finally {
    restore();
  }
});

test("13. only providers with a key are tried", async () => {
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

test.todo("14. with a screenshot, every vision-capable provider is tried before a blind one");
