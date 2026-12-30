// Behaviour checks for streamWithHedge in src/lib/ai/index.ts.
//
// The real module is used; only the provider objects are replaced with timed
// stubs, so candidate selection, the hedge timer, the winner rule and the
// abort of the loser are the production code paths.
import test from "node:test";
import assert from "node:assert/strict";
import { streamWithHedge, providers, type AttemptInfo, type FallbackEvent, type ProviderName } from "../../src/lib/ai";
import { ApiError, type AIProvider, type AIRequestOptions } from "../../src/lib/ai/types";
import { clearUnhealthy } from "../../src/lib/ai/health";

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

interface StubOptions {
  chunks?: string[];
  /** Delay before the first chunk. */
  firstDelayMs?: number;
  /** Delay between later chunks. */
  gapMs?: number;
  fail?: () => Error;
  /** Fail after the chunks instead of before them. */
  failAfter?: boolean;
}

class TimedStub implements AIProvider {
  name: string;
  opts: StubOptions;
  calls: { model: string; apiKey: string; aborted: boolean }[] = [];
  aborts = 0;

  constructor(name: string, opts: StubOptions = {}) {
    this.name = name;
    this.opts = opts;
  }

  listModels(): string[] {
    // "chosen-model" listed last so the primary keeps it (see
    // primaryModel in src/lib/ai/index.ts) while stand-ins use the first.
    return [`${this.name}-first`, "chosen-model"];
  }

  async *streamSolution(options: AIRequestOptions): AsyncGenerator<string> {
    const call = { model: options.model, apiKey: options.apiKey, aborted: false };
    this.calls.push(call);
    const onAbort = () => { call.aborted = true; this.aborts += 1; };
    options.signal?.addEventListener("abort", onAbort, { once: true });
    const chunks = this.opts.chunks ?? [`${this.name}-answer`];
    try {
      const err = this.opts.fail?.();
      if (err && !this.opts.failAfter) throw err;
      for (let i = 0; i < chunks.length; i++) {
        await sleep(i === 0 ? this.opts.firstDelayMs ?? 0 : this.opts.gapMs ?? 0);
        if (options.signal?.aborted) {
          const e = new Error("The operation was aborted");
          e.name = "AbortError";
          throw e;
        }
        yield chunks[i];
      }
      if (err && this.opts.failAfter) throw err;
    } finally {
      options.signal?.removeEventListener("abort", onAbort);
    }
  }
}

const ALL: ProviderName[] = ["groq", "gemini", "openrouter", "nvidia", "openai", "anthropic", "grok"];
const original = { ...providers };

function install(stubs: Partial<Record<ProviderName, TimedStub>>): void {
  for (const name of ALL) {
    (providers as Record<string, AIProvider>)[name] =
      stubs[name] ?? new TimedStub(name, { fail: () => new Error(`${name} should not be called`) });
  }
}
function restore(): void {
  for (const name of ALL) (providers as Record<string, AIProvider>)[name] = original[name];
  clearUnhealthy();
}

const request = (extra: Partial<AIRequestOptions> = {}): AIRequestOptions => ({
  prompt: "Q", model: "chosen-model", apiKey: "", maxTokens: 600, ...extra,
});

async function collect(
  primary: ProviderName,
  opts: AIRequestOptions,
  keys: Record<string, string>,
  enabled: boolean,
  cfg: Parameters<typeof streamWithHedge>[4] = {},
): Promise<string> {
  let out = "";
  for await (const chunk of streamWithHedge(primary, opts, keys, enabled, cfg)) out += chunk;
  return out;
}

test.beforeEach(() => clearUnhealthy());

test("1. a fast first token means no second request at all", async () => {
  const groq = new TimedStub("groq", { chunks: ["fast ", "answer"], firstDelayMs: 5 });
  const gemini = new TimedStub("gemini");
  install({ groq, gemini });
  try {
    const hedged: AttemptInfo[] = [];
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, {
      hedgeAfterMs: 60,
      onHedge: (i) => hedged.push(i),
    });
    assert.equal(out, "fast answer");
    assert.equal(gemini.calls.length, 0);
    assert.equal(hedged.length, 0);
  } finally {
    restore();
  }
});

test("2. a slow provider is hedged on the next configured provider and the first token wins", async () => {
  const groq = new TimedStub("groq", { chunks: ["slow-", "groq"], firstDelayMs: 400, gapMs: 5 });
  const gemini = new TimedStub("gemini", { chunks: ["quick ", "gemini"], firstDelayMs: 10, gapMs: 5 });
  install({ groq, gemini });
  try {
    const hedged: AttemptInfo[] = [];
    let winner: (AttemptInfo & { hedged: boolean }) | null = null;
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, {
      hedgeAfterMs: 40,
      onHedge: (i) => hedged.push(i),
      onWinner: (i) => { winner = i; },
    });
    assert.equal(out, "quick gemini", "only the winner's text is shown");
    assert.equal(gemini.calls.length, 1);
    assert.equal(gemini.calls[0].model, "gemini-first", "a stand-in uses its own first model");
    assert.equal(hedged.length, 1);
    assert.equal(hedged[0].provider, "gemini");
    assert.ok(winner);
    assert.equal(winner!.provider, "gemini");
    assert.equal(winner!.hedged, true);
    // The loser was aborted as soon as the winner produced a token.
    await sleep(30);
    assert.equal(groq.aborts, 1);
    assert.equal(groq.calls[0].aborted, true);
  } finally {
    restore();
  }
});

test("3. with no other provider configured the hedge goes to the same provider", async () => {
  let call = 0;
  const groq = new TimedStub("groq");
  const originalStream = groq.streamSolution.bind(groq);
  groq.streamSolution = function (options: AIRequestOptions) {
    call += 1;
    // First request is slow, the second is quick.
    this.opts = call === 1 ? { chunks: ["slow"], firstDelayMs: 400 } : { chunks: ["second ", "call"], firstDelayMs: 10 };
    return originalStream(options);
  };
  install({ groq });
  try {
    const out = await collect("groq", request(), { groq: "k1" }, true, { hedgeAfterMs: 40 });
    assert.equal(out, "second call");
    assert.equal(groq.calls.length, 2);
    assert.equal(groq.calls[1].model, "chosen-model", "the same request, model included");
    await sleep(30);
    assert.equal(groq.calls[0].aborted, true);
  } finally {
    restore();
  }
});

test("4. the two texts are never interleaved", async () => {
  const groq = new TimedStub("groq", { chunks: ["A1", "A2", "A3"], firstDelayMs: 120, gapMs: 10 });
  const gemini = new TimedStub("gemini", { chunks: ["B1", "B2", "B3"], firstDelayMs: 40, gapMs: 30 });
  install({ groq, gemini });
  try {
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, { hedgeAfterMs: 30 });
    assert.equal(out, "B1B2B3");
  } finally {
    restore();
  }
});

test("5. the original request can still win after the hedge started", async () => {
  const groq = new TimedStub("groq", { chunks: ["primary ", "wins"], firstDelayMs: 70, gapMs: 5 });
  const gemini = new TimedStub("gemini", { chunks: ["hedge"], firstDelayMs: 300 });
  install({ groq, gemini });
  try {
    let winner: (AttemptInfo & { hedged: boolean }) | null = null;
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2" }, true, {
      hedgeAfterMs: 30,
      onWinner: (i) => { winner = i; },
    });
    assert.equal(out, "primary wins");
    assert.equal(winner!.provider, "groq");
    assert.equal(winner!.model, "chosen-model");
    assert.equal(winner!.hedged, true, "a hedge was started even though the primary won");
    await sleep(30);
    assert.equal(gemini.calls[0].aborted, true, "the loser is aborted");
  } finally {
    restore();
  }
});

test("6. a failure is never hedged — it is a fallback", async () => {
  const groq = new TimedStub("groq", { fail: () => new ApiError("Groq API error: 500", 500, "groq") });
  const gemini = new TimedStub("gemini", { chunks: ["fallback"], firstDelayMs: 5 });
  const openai = new TimedStub("openai");
  install({ groq, gemini, openai });
  try {
    const events: FallbackEvent[] = [];
    const hedged: AttemptInfo[] = [];
    const out = await collect("groq", request(), { groq: "k1", gemini: "k2", openai: "k3" }, true, {
      hedgeAfterMs: 20,
      onFallback: (e) => events.push(e),
      onHedge: (i) => hedged.push(i),
    });
    assert.equal(out, "fallback");
    assert.equal(events.length, 1);
    assert.equal(events[0].to, "gemini");
    await sleep(60);
    assert.equal(hedged.length, 0, "no second racer after a failure");
    assert.equal(openai.calls.length, 0);
  } finally {
    restore();
  }
});

test("7. when the first request fails and the hedge fails too, the first error is shown", async () => {
  const groq = new TimedStub("groq", { fail: () => new ApiError("Groq API error: 500 first", 500, "groq") });
  const gemini = new TimedStub("gemini", { fail: () => new ApiError("Gemini API error: 429 second", 429, "gemini") });
  install({ groq, gemini });
  try {
    await assert.rejects(
      collect("groq", request(), { groq: "k1", gemini: "k2" }, true, { hedgeAfterMs: 30 }),
      /Groq API error: 500 first/,
    );
  } finally {
    restore();
  }
});

test("8. with auto-switch off the hedge stays on the chosen provider", async () => {
  const groq = new TimedStub("groq", { chunks: ["slow"], firstDelayMs: 400 });
  const gemini = new TimedStub("gemini");
  install({ groq, gemini });
  try {
    const hedged: AttemptInfo[] = [];
    const ctrl = new AbortController();
    const started = Date.now();
    const run = collect("groq", request({ signal: ctrl.signal }), { groq: "k1", gemini: "k2" }, false, {
      hedgeAfterMs: 30,
      onHedge: (i) => hedged.push(i),
    });
    await sleep(80);
    assert.equal(hedged.length, 1);
    assert.equal(hedged[0].provider, "groq");
    assert.equal(gemini.calls.length, 0);
    ctrl.abort();
    await assert.rejects(run, /aborted/);
    assert.ok(Date.now() - started < 1000);
  } finally {
    restore();
  }
});

test("9. a user cancel stops both requests", async () => {
  const groq = new TimedStub("groq", { chunks: ["slow"], firstDelayMs: 500 });
  const gemini = new TimedStub("gemini", { chunks: ["slow too"], firstDelayMs: 500 });
  install({ groq, gemini });
  try {
    const ctrl = new AbortController();
    const run = collect("groq", request({ signal: ctrl.signal, userSignal: ctrl.signal }), { groq: "k1", gemini: "k2" }, true, {
      hedgeAfterMs: 20,
    });
    await sleep(60);
    ctrl.abort();
    await assert.rejects(run, /aborted/);
    assert.equal(groq.calls[0].aborted, true);
    assert.equal(gemini.calls[0].aborted, true);
  } finally {
    restore();
  }
});

test("10. a screenshot is never hedged to a provider that cannot see it", async () => {
  // The chosen provider (groq) is blind, so the first request is rerouted to a
  // vision provider; the hedge must go to another one that can see, never to
  // groq or nvidia.
  const groq = new TimedStub("groq", { chunks: ["blind"], firstDelayMs: 5 });
  const nvidia = new TimedStub("nvidia", { chunks: ["blind"], firstDelayMs: 5 });
  const gemini = new TimedStub("gemini", { chunks: ["slow ", "vision"], firstDelayMs: 400 });
  const openrouter = new TimedStub("openrouter", { chunks: ["sees ", "it"], firstDelayMs: 10, gapMs: 5 });
  install({ groq, nvidia, gemini, openrouter });
  try {
    const hedged: AttemptInfo[] = [];
    const out = await collect(
      "groq",
      request({ base64Image: "data:image/jpeg;base64,AAA" }),
      { groq: "k1", nvidia: "k2", gemini: "k3", openrouter: "k4" },
      true,
      { hedgeAfterMs: 30, onHedge: (i) => hedged.push(i) },
    );
    assert.equal(out, "sees it");
    assert.equal(hedged.length, 1);
    assert.equal(hedged[0].provider, "openrouter");
    assert.equal(nvidia.calls.length, 0);
    assert.equal(groq.calls.length, 0);
    await sleep(30);
    assert.equal(gemini.calls[0].aborted, true, "the slow vision request is aborted");
  } finally {
    restore();
  }
});

test("11. every attempt is reported for the latency log", async () => {
  const groq = new TimedStub("groq", { chunks: ["x"], firstDelayMs: 5 });
  install({ groq });
  try {
    const attempts: AttemptInfo[] = [];
    const out = await collect("groq", request(), { groq: "k1" }, true, {
      hedgeAfterMs: 200,
      onAttempt: (i) => attempts.push(i),
    });
    assert.equal(out, "x");
    assert.deepEqual(attempts, [{ provider: "groq", model: "chosen-model", attempt: 0 }]);
  } finally {
    restore();
  }
});
