// What the app stores after timing models, and the opt-in benchmark across
// every provider: which model becomes the default, and what is left alone.
//
// The real modelTiming / measure / store code runs; only the provider objects
// are replaced with timed stubs.
import test from "node:test";
import assert from "node:assert/strict";
import { providers, type ProviderName } from "../src/lib/ai";
import { ApiError, type AIProvider, type AIRequestOptions } from "../src/lib/ai/types";
import { useStore, type Settings } from "../src/store/useStore";
import { applyFastestDefault, benchmarkAllProviders, timeProviderModels, type TimableProvider } from "../src/lib/modelTiming";

const ALL: ProviderName[] = ["groq", "gemini", "openrouter", "nvidia", "openai", "anthropic", "grok"];
const original = { ...providers };
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

class Stub implements AIProvider {
  name = "stub";
  calls: string[] = [];
  constructor(
    private readonly delays: Record<string, number>,
    private readonly fail: Record<string, number> = {},
    /** A provider that must never be called: every request fails. */
    private readonly failAll = false,
  ) {}
  listModels(): string[] {
    return [];
  }
  async *streamSolution(options: AIRequestOptions): AsyncGenerator<string> {
    this.calls.push(options.model);
    const status = this.failAll ? 500 : this.fail[options.model];
    if (status !== undefined) throw new ApiError(`stub error ${status}`, status, "stub");
    const delay = this.delays[options.model] ?? 0;
    if (delay) await sleep(delay);
    yield "ok";
  }
}

function install(stubs: Partial<Record<ProviderName, Stub>>): void {
  for (const name of ALL) {
    const stub = stubs[name] ?? new Stub({}, {}, true);
    (providers as Record<string, AIProvider>)[name] = stub;
  }
}
function restore(): void {
  for (const name of ALL) (providers as Record<string, AIProvider>)[name] = original[name];
}

function resetSettings(extra: Partial<Settings> = {}): void {
  useStore.getState().setSettings({
    ...useStore.getState().settings,
    activeProvider: "groq",
    activeModel: "openai/gpt-oss-120b",
    apiKeys: { groq: "gsk", gemini: "gem", openrouter: "", nvidia: "", openai: "", anthropic: "", grok: "" },
    disabledProviders: [],
    autoSwitchProvider: true,
    modelSpeed: {},
    modelSpeedAt: {},
    modelChosen: {},
    ...extra,
  });
}
const settings = () => useStore.getState().settings;

const GROQ: TimableProvider = {
  id: "groq",
  models: ["openai/gpt-oss-120b", "openai/gpt-oss-20b"],
  modelQuality: { "openai/gpt-oss-120b": 2, "openai/gpt-oss-20b": 2 },
};

test.afterEach(() => restore());

test("a model that stopped answering loses its stored time", async () => {
  resetSettings({
    modelSpeed: { "groq:openai/gpt-oss-120b": 900, "groq:openai/gpt-oss-20b": 120 },
    modelSpeedAt: { "groq:openai/gpt-oss-120b": 1, "groq:openai/gpt-oss-20b": 1 },
  });
  install({ groq: new Stub({}, { "openai/gpt-oss-20b": 404 }) });
  const { speed, measured } = await timeProviderModels(GROQ, "gsk");
  assert.equal(speed["groq:openai/gpt-oss-20b"], undefined, "a retired model must not stay the fastest");
  assert.ok(speed["groq:openai/gpt-oss-120b"] < 900);
  assert.equal(measured["groq:openai/gpt-oss-120b"], speed["groq:openai/gpt-oss-120b"]);
  assert.equal(measured["groq:openai/gpt-oss-20b"], undefined);
  const at = settings().modelSpeedAt!;
  assert.ok(at["groq:openai/gpt-oss-120b"] > 1, "the measurement is dated");
  assert.equal(at["groq:openai/gpt-oss-20b"], undefined);
});

test("when nothing answers, the stored times are kept", async () => {
  resetSettings({
    modelSpeed: { "groq:openai/gpt-oss-120b": 900, "groq:openai/gpt-oss-20b": 120 },
    modelSpeedAt: { "groq:openai/gpt-oss-120b": 1, "groq:openai/gpt-oss-20b": 1 },
  });
  install({ groq: new Stub({}, { "openai/gpt-oss-120b": 429, "openai/gpt-oss-20b": 429 }) });
  const { speed, measured } = await timeProviderModels(GROQ, "gsk");
  assert.deepEqual(speed, { "groq:openai/gpt-oss-120b": 900, "groq:openai/gpt-oss-20b": 120 });
  assert.deepEqual(measured, {});
});

test("the default is chosen from what was just measured, not from an old faster number", () => {
  resetSettings({
    modelSpeed: { "groq:openai/gpt-oss-120b": 100, "groq:openai/gpt-oss-20b": 800 },
    modelSpeedAt: { "groq:openai/gpt-oss-120b": 1, "groq:openai/gpt-oss-20b": 1 },
  });
  // Only the 20B model answered this time.
  const switched = applyFastestDefault(GROQ, { "groq:openai/gpt-oss-20b": 300 });
  assert.equal(switched, "openai/gpt-oss-20b");
  assert.equal(settings().activeModel, "openai/gpt-oss-20b");
});

test("a model chosen by hand is never replaced by the fastest default", () => {
  resetSettings({ modelChosen: { groq: true } });
  assert.equal(applyFastestDefault(GROQ, { "groq:openai/gpt-oss-20b": 300 }), null);
  assert.equal(settings().activeModel, "openai/gpt-oss-120b");
});

test("a provider that is not the active one keeps its measurements but not the default", () => {
  resetSettings({ activeProvider: "gemini", activeModel: "gemini-3.6-flash" });
  assert.equal(applyFastestDefault(GROQ, { "groq:openai/gpt-oss-20b": 300 }), null);
  assert.equal(settings().activeModel, "gemini-3.6-flash");
});

const PROVIDERS: TimableProvider[] = [
  GROQ,
  {
    id: "gemini",
    models: ["gemini-3.6-flash", "gemini-3.8-flash", "gemini-3.1-flash-lite"],
    modelQuality: { "gemini-3.6-flash": 2, "gemini-3.8-flash": 2, "gemini-3.1-flash-lite": 1 },
  },
  { id: "openrouter", models: ["openrouter/auto"], modelQuality: { "openrouter/auto": 3 } },
];
const KEYS = { groq: "gsk", gemini: "gem", openrouter: "" };
// The lite model is the fastest of all; the fastest standard model is Groq's 20B.
const DELAYS = {
  "gemini-3.1-flash-lite": 0,
  "openai/gpt-oss-20b": 10,
  "openai/gpt-oss-120b": 60,
  "gemini-3.6-flash": 60,
  "gemini-3.8-flash": 60,
};

test("the benchmark tests every model of every provider with a key and makes the fastest standard one the default", async () => {
  resetSettings({ modelChosen: { groq: true } });
  const groq = new Stub(DELAYS);
  const gemini = new Stub(DELAYS);
  const openrouter = new Stub(DELAYS);
  install({ groq, gemini, openrouter });
  const progress: { done: number; total: number; round: number; rounds: number }[] = [];
  const outcome = await benchmarkAllProviders(PROVIDERS, KEYS, {
    gapMs: 0,
    onProgress: (p) => progress.push({ done: p.done, total: p.total, round: p.round, rounds: p.rounds }),
  });

  assert.equal(outcome.completed, true);
  assert.equal(outcome.providers, 2);
  assert.equal(outcome.models, 5);
  assert.equal(outcome.answered, 5);
  // Every model twice, and nothing was sent to the provider without a key.
  assert.equal(groq.calls.length, 4);
  assert.equal(gemini.calls.length, 6);
  assert.equal(openrouter.calls.length, 0);
  // The ranking lists the lite model first — it is the fastest — but the
  // default is the fastest standard-quality model.
  assert.equal(outcome.ranked[0].model, "gemini-3.1-flash-lite");
  assert.equal(outcome.winner?.provider, "groq");
  assert.equal(outcome.winner?.model, "openai/gpt-oss-20b");
  assert.equal(settings().activeProvider, "groq");
  assert.equal(settings().activeModel, "openai/gpt-oss-20b");
  // The app picked it, so later timings may replace it again.
  assert.equal(settings().modelChosen?.groq, false);
  // The failover rule is untouched.
  assert.equal(settings().autoSwitchProvider, true);
  // Progress counts every request of both rounds.
  assert.equal(progress.at(-1)?.total, 10);
  assert.equal(progress.at(-1)?.done, 10);
  assert.deepEqual([...new Set(progress.map((p) => p.round))], [1, 2]);
  assert.ok(progress.every((p) => p.rounds === 2));
  // The times are stored and dated.
  assert.equal(Object.keys(settings().modelSpeed ?? {}).length, 5);
  assert.equal(Object.keys(settings().modelSpeedAt ?? {}).length, 5);
});

test("a stopped benchmark stores its times but leaves the default alone", async () => {
  resetSettings();
  const groq = new Stub(DELAYS);
  const gemini = new Stub(DELAYS);
  install({ groq, gemini });
  const ctrl = new AbortController();
  const outcome = await benchmarkAllProviders(PROVIDERS, KEYS, {
    gapMs: 0,
    signal: ctrl.signal,
    onProgress: (p) => { if (p.done === 2) ctrl.abort(); },
  });
  assert.equal(outcome.completed, false);
  assert.equal(outcome.winner, null);
  assert.equal(settings().activeProvider, "groq");
  assert.equal(settings().activeModel, "openai/gpt-oss-120b");
  assert.equal(gemini.calls.length, 0, "the run stopped before the next provider");
  assert.ok((settings().modelSpeed ?? {})["groq:openai/gpt-oss-20b"] !== undefined, "what was measured is kept");
});

test("a benchmark where nothing answers changes nothing", async () => {
  resetSettings();
  install({ groq: new Stub({}, { "openai/gpt-oss-120b": 500, "openai/gpt-oss-20b": 500 }), gemini: new Stub({}, { "gemini-3.6-flash": 500, "gemini-3.8-flash": 500, "gemini-3.1-flash-lite": 500 }) });
  const outcome = await benchmarkAllProviders(PROVIDERS, KEYS, { gapMs: 0 });
  assert.equal(outcome.completed, true);
  assert.equal(outcome.answered, 0);
  assert.equal(outcome.winner, null);
  assert.equal(settings().activeModel, "openai/gpt-oss-120b");
  assert.deepEqual(settings().modelSpeed, {});
});

test("when no standard model answers, the fastest measured model is used", async () => {
  resetSettings();
  install({
    groq: new Stub({}, { "openai/gpt-oss-120b": 404, "openai/gpt-oss-20b": 404 }),
    gemini: new Stub({ "gemini-3.1-flash-lite": 5 }, { "gemini-3.6-flash": 404, "gemini-3.8-flash": 404 }),
  });
  const outcome = await benchmarkAllProviders(PROVIDERS, KEYS, { gapMs: 0 });
  assert.equal(outcome.winner?.provider, "gemini");
  assert.equal(outcome.winner?.model, "gemini-3.1-flash-lite");
  assert.equal(settings().activeModel, "gemini-3.1-flash-lite");
});
