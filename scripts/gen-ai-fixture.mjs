#!/usr/bin/env node
// Writes the fixture the Rust AI rules are checked against.
//
// The TypeScript in src/lib/ai/ is the reference: the model catalog, the
// order providers are tried in, the stand-in model, the health memory and
// the speed measurements. This script runs it over a fixed set of requests
// and writes what it produced to
// rust/crates/cloakiq-core/tests/fixtures/ai-parity.jsonl, one JSON object
// per line. Each record starts with "k", the kind of call:
//
//   catalog      one provider's models, quality tiers, vision and warm host
//   order        candidateOrder(primary, options, keys, enabled, speed, at)
//   hedge        the provider and model a hedge request goes to
//   standin      standInModel(provider, speed, at, hasImage)
//   band/label   speedBand(ms), speedLabel(ms)
//   group        groupModelsByTier(models, quality, speed, provider)
//   has          hasMeasurements(speed, provider, models)
//   providerSpeed providerSpeed(speed, provider, models?)
//   fresh        freshSpeed(speed, at, now, maxAge)
//   pick         pickFastestGood(provider, models, speed, quality)
//   rank         rankMeasuredModels(providers, speed)
//   pickOverall  pickFastestOverall(providers, speed)
//   ranked       rankedModels(provider, models, speed)
//   fingerprint  failureFingerprint(key, model)
//   sticky       isStickyStatus(status) for a list of statuses
//   healthSeq    markUnhealthy / isUnhealthy / clearUnhealthy, step by step
//   describe     describeFailure(event)
//   allFailed    the message of AllProvidersFailedError
//   oneLine      oneLine(text)
//
// Run it again after changing the TypeScript, then run the Rust tests:
// `node scripts/gen-ai-fixture.mjs && (cd rust && cargo test)`.
//
//   node scripts/gen-ai-fixture.mjs            write the fixture
//   node scripts/gen-ai-fixture.mjs --check    fail if it is out of date
//
// The clock is fixed, so the file is the same on every machine. Numbers the
// fixture cannot hold (NaN, Infinity) are written as the strings "NaN",
// "Infinity" and "-Infinity".
import { build } from "esbuild";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const outFile = join(root, "rust/crates/cloakiq-core/tests/fixtures/ai-parity.jsonl");
const check = process.argv.includes("--check");

// --- The reference modules, bundled so Node can import them. ---------------
const outDir = mkdtempSync(join(tmpdir(), "cloakiq-ai-fixture-"));
await build({
  stdin: {
    contents: [
      'export * from "./src/lib/ai/index";',
      'export * from "./src/lib/ai/health";',
      'export * from "./src/lib/ai/speed";',
      'export { MODEL_QUALITY } from "./src/lib/ai/catalog";',
      'export { OPENROUTER_FREE_MODELS } from "./src/lib/ai/openrouter";',
      'export { NVIDIA_MODELS } from "./src/lib/ai/nvidia";',
      'export { REQUESTY_MODELS } from "./src/lib/ai/requesty";',
      'export { COHERE_MODELS } from "./src/lib/ai/cohere";',
      'export { HUGGINGFACE_MODELS } from "./src/lib/ai/huggingface";',
      'export { MAX_MODELS } from "./src/lib/ai/measure";',
    ].join("\n"),
    resolveDir: root,
    sourcefile: "ai-fixture-entry.ts",
    loader: "ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile: join(outDir, "ai.mjs"),
  outExtension: { ".js": ".mjs" },
  logLevel: "silent",
});

// 3 December 2026, 10:30 UTC - the instant the other fixtures use.
const NOW = Date.UTC(2026, 11, 3, 10, 30, 0);
const DAY = 24 * 60 * 60 * 1000;

const ai = await import(pathToFileURL(join(outDir, "ai.mjs")).href);
rmSync(outDir, { recursive: true, force: true });

const {
  providers,
  candidateOrder,
  standInModel,
  warmProviderConnection,
  describeFailure,
  AllProvidersFailedError,
  clearUnhealthy,
  failureFingerprint,
  isStickyStatus,
  isUnhealthy,
  markUnhealthy,
  speedBand,
  bandLabel,
  speedLabel,
  getModelSpeed,
  groupModelsByTier,
  hasMeasurements,
  providerSpeed,
  freshSpeed,
  rankMeasuredModels,
  pickFastestOverall,
  pickFastestGood,
  rankedModels,
  MODEL_QUALITY,
  OPENROUTER_FREE_MODELS,
  NVIDIA_MODELS,
  REQUESTY_MODELS,
  COHERE_MODELS,
  HUGGINGFACE_MODELS,
  UNHEALTHY_WINDOW_MS,
  FAST_MAX_MS,
  BALANCED_MAX_MS,
  MEASUREMENT_MAX_AGE_MS,
} = ai;

// The rules read the clock; the fixture has one instant.
Date.now = () => NOW;

const ALL = ["groq", "gemini", "openrouter", "nvidia", "requesty", "cohere", "huggingface", "openai", "anthropic", "grok"];
// Filled in by the catalog loop: the providers that cannot look at a screenshot.
const blind = new Set();
const modelsOf = (p) => providers[p].listModels();
// Labels are scoped per provider: the same model id can be listed by two
// providers (openai/gpt-oss-20b is on both Groq and NVIDIA), and one
// provider's label must not become the other's name in the catalog.
const namedByProvider = {
  openrouter: new Map(OPENROUTER_FREE_MODELS.map((m) => [m.id, m])),
  nvidia: new Map(NVIDIA_MODELS.map((m) => [m.id, m])),
  requesty: new Map(REQUESTY_MODELS.map((m) => [m.id, m])),
  cohere: new Map(COHERE_MODELS.map((m) => [m.id, m])),
  huggingface: new Map(HUGGINGFACE_MODELS.map((m) => [m.id, m])),
};

const records = [];
const emit = (record) => records.push(record);

// --- The catalog -----------------------------------------------------------
for (const p of ALL) {
  const models = modelsOf(p).map((id) => ({
    id,
    name: namedByProvider[p]?.get(id)?.name ?? id,
    desc: namedByProvider[p]?.get(id)?.desc ?? "",
    q: MODEL_QUALITY[p]?.[id] ?? 2,
  }));
  // A provider that cannot see is moved behind one that can when a request
  // carries a screenshot, even with auto-switch off.
  const keys = Object.fromEntries(ALL.map((name) => [name, `k-${name}`]));
  const withImage = candidateOrder(p, { model: models[0].id, base64Image: "x" }, keys, false);
  const cannotSee = withImage[0] !== p;
  if (cannotSee) blind.add(p);
  // The address a connection is warmed against.
  const calls = [];
  const realFetch = globalThis.fetch;
  globalThis.fetch = (url, init) => {
    calls.push({ url, method: init?.method });
    return Promise.resolve(new Response("", { status: 200 }));
  };
  warmProviderConnection(p);
  globalThis.fetch = realFetch;
  emit({ k: "catalog", p, models, blind: cannotSee, warm: calls[0]?.url ?? null });
}

// --- Measurements ----------------------------------------------------------
// A spread of first-token times over every listed model, different for each.
const spread = {};
for (const p of ALL) {
  modelsOf(p).forEach((model, i) => {
    spread[`${p}:${model}`] = 250 + 173 * i + 41 * ALL.indexOf(p);
  });
}
const pick = (pairs) => Object.fromEntries(pairs);
const speedSets = {
  // What the fixture calls each set: [speed, at]
  empty: [{}, undefined],
  spread: [spread, undefined],
  fresh: [spread, Object.fromEntries(Object.keys(spread).map((key) => [key, NOW - 60_000]))],
  stale: [
    spread,
    Object.fromEntries(
      Object.keys(spread).map((key, i) => [key, i % 2 === 0 ? NOW - 60_000 : NOW - 8 * DAY]),
    ),
  ],
  edge: [
    spread,
    Object.fromEntries(Object.keys(spread).map((key, i) => [key, NOW - (i % 3 === 0 ? MEASUREMENT_MAX_AGE_MS : 1)])),
  ],
  partial: [
    pick([
      ["groq:openai/gpt-oss-20b", 310],
      ["gemini:gemini-3.8-flash", 280],
      ["openai:gpt-5.6-sol", 900],
      ["grok:grok-4.3", 120],
      ["anthropic:claude-opus-5", 1500],
    ]),
    Object.fromEntries(
      ["groq:openai/gpt-oss-20b", "gemini:gemini-3.8-flash", "openai:gpt-5.6-sol", "grok:grok-4.3", "anthropic:claude-opus-5"].map(
        (key) => [key, NOW - 5_000],
      ),
    ),
  ],
  ties: [
    Object.fromEntries(ALL.map((p) => [`${p}:${modelsOf(p)[0]}`, 500])),
    Object.fromEntries(ALL.map((p) => [`${p}:${modelsOf(p)[0]}`, NOW - 1])),
  ],
  // Only the models that are not standard quality were measured.
  lite: [
    pick([
      ["gemini:gemini-3.1-flash-lite", 90],
      ["openrouter:openrouter/auto", 300],
      ["openai:gpt-4o", 110],
      ["anthropic:claude-opus-5", 200],
      ["grok:grok-4.6", 140],
      ["openrouter:liquid/lfm-2.5-2.6b:free", 70],
    ]),
    undefined,
  ],
  // Measurements of models no provider lists any more, next to a few live.
  retired: [
    pick([
      ["gemini:gemini-2.5-flash", 60],
      ["groq:llama-3.3-70b-versatile", 75],
      ["openai:gpt-4o-mini", 50],
      ["grok:grok-4.6", 400],
      ["nvidia:nvidia/llama-3.1-nemotron-70b-instruct", 333],
      ["groqx:openai/gpt-oss-20b", 10],
      ["groq:", 5],
    ]),
    undefined,
  ],
  // Values a JSON file cannot hold.
  odd: [
    {
      "groq:openai/gpt-oss-120b": Number.NaN,
      "groq:openai/gpt-oss-20b": 420,
      "gemini:gemini-3.6-flash": Number.POSITIVE_INFINITY,
      "gemini:gemini-3.8-flash": 380,
      "openai:gpt-5.6-terra": Number.NEGATIVE_INFINITY,
      "openai:gpt-5.6-luna": 700,
      "grok:grok-4.5": "700",
      "anthropic:claude-sonnet-5": null,
      "nvidia:mistralai/mixtral-8x22b-v0.1": 640,
    },
    undefined,
  ],
};
const speedNames = Object.keys(speedSets);
const speedOf = (name) => (name === "none" ? [undefined, undefined] : speedSets[name]);

// --- Who is configured, and who is remembered as unhealthy -----------------
const keySets = {
  none: {},
  all: Object.fromEntries(ALL.map((p) => [p, `k-${p}`])),
  some: { groq: "k-groq", gemini: "k-gemini", openai: "k-openai" },
  blank: {
    groq: "  ",
    gemini: "",
    openrouter: "\t\n",
    nvidia: "k-nvidia",
    openai: " k-openai ",
    anthropic: "k-anthropic",
  },
  unknown: {
    groq: "k-groq",
    gemini: "k-gemini",
    openrouter: "k-openrouter",
    mistral: "k-mistral",
    "": "k-empty",
  },
};

// The model the request was made with: a real one, but not the default.
const chosen = (p) => modelsOf(p).at(-1);

// What a provider would answer with under a scenario.
const standIn = (p, speedName, image) => {
  const [speed, at] = speedOf(speedName);
  return standInModel(p, speed, at, image);
};

// A scenario is a key set, a measurement set and the failures remembered.
const scenarios = [];
const add = (keys, speedName, sick = []) => scenarios.push({ keys: keySets[keys], keysName: keys, speedName, sick });

add("none", "none");
add("all", "none");
add("some", "none");
add("blank", "none");
add("unknown", "none");
for (const speedName of speedNames) add("all", speedName);
add("some", "spread");
add("some", "fresh");
add("blank", "fresh");
// A stand-in that failed with the key and model it would use now.
add("all", "none", [
  { p: "gemini", ago: 1000 },
  { p: "openai", ago: 1000 },
]);
add("all", "fresh", [
  { p: "groq", ago: 5 * 60_000 },
  { p: "grok", ago: 5 * 60_000 },
]);
// The chosen provider itself failed.
add("all", "none", [{ p: "primary", ago: 1000 }]);
add("all", "fresh", [{ p: "primary", ago: 1000 }]);
// A failure that was with another key, another model, or has expired.
add("all", "none", [{ p: "gemini", ago: 1000, key: "old-key" }]);
add("all", "none", [{ p: "gemini", ago: 1000, model: "some-other-model" }]);
add("all", "none", [{ p: "gemini", ago: UNHEALTHY_WINDOW_MS + 1 }]);
add("all", "none", [{ p: "gemini", ago: UNHEALTHY_WINDOW_MS }]);
add("all", "none", [{ p: "gemini", ago: -5000 }]);
add("blank", "fresh", [
  { p: "openai", ago: 1000 },
  { p: "nvidia", ago: 1000 },
]);
add("some", "fresh", [
  { p: "primary", ago: 1000 },
  { p: "gemini", ago: 1000 },
  { p: "openai", ago: 1000 },
]);
add("all", "partial", [
  { p: "gemini", ago: 1000 },
  { p: "primary", ago: 1000 },
  { p: "anthropic", ago: 1000 },
]);

const IMAGE = "data:image/png;base64,iVBORw0KGgo=";

function setup(sc, primary, image) {
  clearUnhealthy();
  const model = chosen(primary);
  const [speed, at] = speedOf(sc.speedName);
  const sick = sc.sick.map((s) => {
    const p = s.p === "primary" ? primary : s.p;
    const key = s.key ?? sc.keys[p] ?? "";
    const sickModel = s.model ?? (p === primary ? model : standInModel(p, speed, at, image));
    const at_ = typeof s.ago === "number" ? NOW - s.ago : NOW;
    markUnhealthy(p, failureFingerprint(key, sickModel), at_);
    return { p, key, model: sickModel, at: at_ };
  });
  return { model, speed, at, sick };
}

for (const sc of scenarios) {
  for (const primary of ALL) {
    for (const image of [false, true]) {
      for (const enabled of [false, true]) {
        const { model, speed, at, sick } = setup(sc, primary, image);
        const options = { model, base64Image: image ? IMAGE : undefined };
        const out = candidateOrder(primary, options, sc.keys, enabled, speed, at);
        emit({
          k: "order",
          primary,
          image,
          enabled,
          model,
          keys: sc.keys,
          speed,
          at,
          sick,
          out,
        });

        // The hedge goes to the next provider that can take the request.
        const order = candidateOrder(primary, options, sc.keys, enabled, speed, at);
        const canTake = (name) => !image || !blind.has(name);
        const hedgeName = order.slice(1).find(canTake) ?? order[0] ?? primary;
        const hedgeModel =
          hedgeName === primary ? model : standInModel(hedgeName, speed, at, image);
        emit({
          k: "hedge",
          primary,
          image,
          enabled,
          model,
          keys: sc.keys,
          speed,
          at,
          sick,
          out: { provider: hedgeName, model: hedgeModel },
        });
      }
    }
  }
}

// --- The stand-in model ----------------------------------------------------
for (const p of ALL) {
  for (const image of [false, true]) {
    for (const speedName of ["none", ...speedNames]) {
      const [speed, at] = speedOf(speedName);
      emit({
        k: "standin",
        p,
        image,
        speed,
        at,
        out: standInModel(p, speed, at, image),
      });
    }
  }
}

// --- Bands and labels ------------------------------------------------------
const times = [
  null,
  undefined,
  "NaN",
  "Infinity",
  "-Infinity",
  0,
  -0,
  1,
  0.4,
  0.5,
  1.5,
  2.5,
  -0.4,
  -0.5,
  -1.5,
  -2.5,
  0.49999999999999994,
  1.005,
  1.015,
  1.025,
  1.035,
  1.045,
  1.055,
  499.5,
  799,
  799.999,
  800,
  800.5,
  999,
  999.5,
  1000,
  1005,
  1015,
  1025,
  1035,
  1045,
  1049,
  1050,
  1055,
  1149.999,
  1150,
  1249.999,
  1250,
  1349.999,
  1350,
  1449.999,
  1450,
  1549.999,
  1550,
  1599,
  1600,
  1600.5,
  1601,
  1999.99,
  2000,
  2149.5,
  2150,
  2249.999,
  2250,
  2349.999,
  2350,
  123456.789,
  1e9,
  1e15,
  -1500,
  -0.04,
];
for (const ms of times) {
  // "NaN" and "Infinity" stand for the numbers a JSON file cannot hold.
  const value = typeof ms === "string" ? Number(ms) : ms;
  const band = speedBand(value);
  emit({ k: "band", ms: value, band, label: bandLabel(band) });
  emit({ k: "label", ms: value, out: speedLabel(value) });
}

// --- Grouping, speeds and picking ------------------------------------------
const customQuality = { "lite-x": 1, "std-x": 2, "flag-x": 3 };
const customModels = ["flag-x", "std-x", "lite-x", "unlisted-x"];
const customSpeed = pick([
  ["c:std-x", 600],
  ["c:lite-x", 120],
  ["c:flag-x", 900],
  ["c:unlisted-x", 300],
]);

for (const p of ALL) {
  const models = modelsOf(p);
  for (const speedName of speedNames) {
    const [speed] = speedOf(speedName);
    emit({
      k: "group",
      p,
      models,
      quality: MODEL_QUALITY[p],
      speed,
      out: groupModelsByTier(models, MODEL_QUALITY[p], speed, p),
    });
    emit({ k: "has", p, models, speed, out: hasMeasurements(speed, p, models) });
    emit({ k: "ranked", p, models, speed, out: rankedModels(p, models, speed) });
    emit({
      k: "pick",
      p,
      models,
      quality: MODEL_QUALITY[p],
      speed,
      out: pickFastestGood(p, models, speed, MODEL_QUALITY[p]),
    });
    for (const listed of [null, [], models]) {
      emit({
        k: "providerSpeed",
        p,
        models: listed,
        speed,
        out: providerSpeed(speed, p, listed ?? undefined),
      });
    }
  }
}
for (const [speedName, speed] of [["none", undefined], ...speedNames.map((n) => [n, speedSets[n][0]])]) {
  emit({
    k: "group",
    p: null,
    models: customModels,
    quality: customQuality,
    speed,
    out: groupModelsByTier(customModels, customQuality, speed),
  });
  emit({
    k: "group",
    p: "c",
    models: customModels,
    quality: customQuality,
    speed: speedName === "none" ? undefined : customSpeed,
    out: groupModelsByTier(customModels, customQuality, speedName === "none" ? undefined : customSpeed, "c"),
  });
  emit({
    k: "pick",
    p: "c",
    models: customModels,
    quality: customQuality,
    speed,
    out: pickFastestGood("c", customModels, speed, customQuality),
  });
  emit({
    k: "pick",
    p: "c",
    models: customModels,
    speed,
    out: pickFastestGood("c", customModels, speed),
  });
  emit({ k: "has", p: "c", models: customModels, speed, out: hasMeasurements(speed, "c", customModels) });
  emit({ k: "ranked", p: "c", models: customModels, speed, out: rankedModels("c", customModels, speed) });
}

// How long a measurement is trusted.
const aged = (ages) =>
  Object.fromEntries(Object.keys(spread).map((key, i) => [key, NOW - ages[i % ages.length]]));
const freshCases = [
  { speed: spread, at: aged([1000]), now: NOW },
  { speed: spread, at: aged([MEASUREMENT_MAX_AGE_MS]), now: NOW },
  { speed: spread, at: aged([MEASUREMENT_MAX_AGE_MS + 1]), now: NOW },
  { speed: spread, at: aged([-1]), now: NOW },
  { speed: spread, at: aged([1000, MEASUREMENT_MAX_AGE_MS + 1, -5]), now: NOW },
  { speed: spread, at: aged([1000]), now: NOW, maxAge: 0 },
  { speed: spread, at: aged([0]), now: NOW, maxAge: 0 },
  { speed: spread, at: aged([1000]), now: NOW, maxAge: -1 },
  { speed: spread, at: {}, now: NOW },
  { speed: spread, at: undefined, now: NOW },
  { speed: undefined, at: aged([1000]), now: NOW },
  { speed: {}, at: aged([1000]), now: NOW },
  { speed: spread, at: aged([1000]), now: NOW + DAY },
  { speed: spread, at: aged([1000]), now: NOW - DAY },
  {
    speed: { "groq:openai/gpt-oss-120b": Number.NaN, "gemini:gemini-3.6-flash": 500 },
    at: { "groq:openai/gpt-oss-120b": NOW, "gemini:gemini-3.6-flash": NOW },
    now: NOW,
  },
  {
    speed: { "groq:openai/gpt-oss-120b": 300, "gemini:gemini-3.6-flash": 500 },
    at: { "groq:openai/gpt-oss-120b": Number.NaN, "gemini:gemini-3.6-flash": Number.POSITIVE_INFINITY },
    now: NOW,
  },
  { speed: spread, at: Object.fromEntries(Object.keys(spread).map((key) => [key, "soon"])), now: NOW },
];
for (const c of freshCases) {
  emit({
    k: "fresh",
    speed: c.speed,
    at: c.at,
    now: c.now,
    maxAge: c.maxAge,
    out: freshSpeed(c.speed, c.at, c.now, c.maxAge),
  });
}

// Every measured model of several providers, fastest first.
const rankSets = [
  ALL.map((p) => ({ id: p, models: modelsOf(p), modelQuality: MODEL_QUALITY[p] })),
  ["groq", "gemini", "openai"].map((p) => ({ id: p, models: modelsOf(p), modelQuality: MODEL_QUALITY[p] })),
  ALL.map((p) => ({ id: p, models: modelsOf(p) })),
  [{ id: "c", models: customModels, modelQuality: customQuality }],
  [{ id: "c", models: customModels }],
  [],
];
for (const providers_ of rankSets) {
  for (const speedName of ["none", ...speedNames]) {
    const [speed] = speedOf(speedName);
    emit({ k: "rank", providers: providers_, speed, out: rankMeasuredModels(providers_, speed) });
    emit({ k: "pickOverall", providers: providers_, speed, out: pickFastestOverall(providers_, speed) });
  }
}

// --- Health ----------------------------------------------------------------
const fingerprintCases = [
  ["key", "model"],
  ["  key  ", "model"],
  ["", ""],
  ["\tkey\n", "gpt-5.6-sol"],
  ["k\u00a0x", "m"],
  ["k", "m\u0000n"],
  ["\ufeffkey", "model"],
];
for (const [key, model] of fingerprintCases) {
  emit({ k: "fingerprint", key, model, out: failureFingerprint(key, model) });
}

const statuses = [401, 403, 404, 410, 429, 500, 502, 503, 0, 200, 400, 401.5, null, undefined, "401"];
emit({ k: "sticky", statuses, out: statuses.map((status) => isStickyStatus(status)) });

const healthSteps = [
  [{ op: "is", p: "groq", fp: "a", now: NOW }],
  [{ op: "mark", p: "groq", fp: "a", now: NOW }, { op: "is", p: "groq", fp: "a", now: NOW }],
  [
    { op: "mark", p: "groq", fp: "a", now: NOW },
    { op: "is", p: "groq", fp: "a", now: NOW + UNHEALTHY_WINDOW_MS - 1 },
    { op: "is", p: "groq", fp: "a", now: NOW + UNHEALTHY_WINDOW_MS },
    { op: "is", p: "groq", fp: "a", now: NOW + UNHEALTHY_WINDOW_MS + 1 },
  ],
  [
    { op: "mark", p: "groq", fp: "a", now: NOW },
    { op: "is", p: "groq", fp: "b", now: NOW },
    { op: "is", p: "groq", fp: "a", now: NOW },
  ],
  [
    { op: "mark", p: "groq", fp: "a", now: NOW },
    { op: "mark", p: "gemini", fp: "b", now: NOW },
    { op: "clear", p: "groq" },
    { op: "is", p: "groq", fp: "a", now: NOW },
    { op: "is", p: "gemini", fp: "b", now: NOW },
  ],
  [
    { op: "mark", p: "groq", fp: "a", now: NOW },
    { op: "mark", p: "gemini", fp: "b", now: NOW },
    { op: "clearAll" },
    { op: "is", p: "groq", fp: "a", now: NOW },
    { op: "is", p: "gemini", fp: "b", now: NOW },
  ],
  [
    { op: "mark", p: "groq", fp: "a", now: NOW },
    { op: "mark", p: "groq", fp: "b", now: NOW + 1000 },
    { op: "is", p: "groq", fp: "a", now: NOW + 2000 },
    { op: "is", p: "groq", fp: "b", now: NOW + 2000 },
  ],
  [
    { op: "mark", p: "groq", fp: "a", now: NOW },
    { op: "is", p: "gemini", fp: "a", now: NOW },
    { op: "is", p: "groq", fp: "a", now: NOW - 1 },
  ],
  [
    { op: "mark", p: "groq", fp: "a", now: NOW },
    { op: "mark", p: "groq", fp: "a", now: NOW + 5000 },
    { op: "is", p: "groq", fp: "a", now: NOW + UNHEALTHY_WINDOW_MS },
  ],
];
for (const steps of healthSteps) {
  clearUnhealthy();
  const out = [];
  for (const step of steps) {
    if (step.op === "mark") markUnhealthy(step.p, step.fp, step.now);
    else if (step.op === "is") out.push(isUnhealthy(step.p, step.fp, step.now));
    else if (step.op === "clear") clearUnhealthy(step.p);
    else clearUnhealthy();
  }
  emit({ k: "healthSeq", steps, out });
}

// --- Notices and the error every provider failing leaves behind ------------
for (const from of ALL) {
  for (const reason of ["vision", "quota", "error"]) {
    for (const status of [undefined, null, 0, 401, 402, 403, 404, 410, 429, 500, 503]) {
      const event = { from, to: "gemini", reason };
      if (status !== undefined) event.status = status;
      // 402, 403 and 410 are the failures whose provider wording is
      // shown; the 500 case carries a message too, to prove it stays
      // hidden there.
      const message =
        status === 402
          ? "Payment required: this Hugging Face account has no inference credits left. Buy credits or upgrade to continue."
          : status === 403
          ? "The Gemini API free tier is not available for this project. To continue, please verify your project and enable billing."
          : status === 410
            ? "deepseek-ai/deepseek-v4.1-flash has reached its end of life on 2026-11-16T08:00:00Z and is no longer available. Please switch to a non-deprecated model."
            : status === 500
              ? "Internal error. Please try again later."
              : undefined;
      if (message !== undefined) event.message = message;
      const record = { k: "describe", from, to: "gemini", reason, status, out: describeFailure(event) };
      if (message !== undefined) record.message = message;
      emit(record);
    }
  }
}

const long = "x".repeat(139);
const failures = [
  { failures: [{ name: "groq", message: "Groq API error: 429 rate limit", status: 429 }], onlyOne: true },
  { failures: [{ name: "groq", message: "Groq API error: 429 rate limit", status: 429 }], onlyOne: false },
  {
    failures: [
      { name: "groq", message: "Groq API error: 429", status: 429 },
      { name: "gemini", message: "Gemini API error: 500", status: 500 },
    ],
    onlyOne: false,
  },
  {
    failures: [
      { name: "groq", message: "  first \n\n failure  ", status: 429 },
      { name: "gemini", message: "second", status: 500 },
      { name: "openai", message: "third", status: 401 },
    ],
    onlyOne: true,
  },
  {
    failures: [
      { name: "groq", message: "Groq failed" },
      { name: "gemini", message: "a".repeat(141) },
    ],
    onlyOne: false,
  },
  {
    failures: [
      { name: "groq", message: "Groq failed" },
      { name: "gemini", message: "a".repeat(140) },
      { name: "openai", message: "b".repeat(200) },
      { name: "grok", message: `${"c".repeat(138)}\u{1f600}tail` },
    ],
    onlyOne: false,
  },
  {
    failures: [
      { name: "groq", message: "line one\nline two\ttabbed" },
      { name: "gemini", message: "\u00a0\ufeffnon-breaking\u00a0" },
      { name: "openai", message: `${"e".repeat(136)}\u{1f600}\u{1f600}` },
    ],
    onlyOne: false,
  },
  { failures: [], onlyOne: true },
];
for (const f of failures) {
  let out;
  try {
    out = new AllProvidersFailedError(f.failures, f.onlyOne).message;
  } catch (err) {
    out = `threw: ${err.message}`;
  }
  emit({ k: "allFailed", failures: f.failures, onlyOne: f.onlyOne, out });
}

const oneLines = [
  "",
  "   ",
  "short",
  "  two  words  ",
  "line\nbreak\ttab",
  "a".repeat(140),
  "a".repeat(141),
  `${"b".repeat(139)}\u{1f600}`,
  `${"c".repeat(138)}\u{1f600}\u{1f600}`,
  `${"d".repeat(137)}\u{1f600}x`,
  "\u00a0\ufeffnon-breaking\u00a0",
  `${"e".repeat(130)}\u00e9\u00e9\u00e9\u00e9\u00e9\u00e9\u00e9\u00e9\u00e9\u00e9`,
  "x\u0000y",
  "\u2028\u2029separators\u2003",
];
for (const text of oneLines) {
  // oneLine is not exported: the error every provider failing leaves behind
  // is built with it, so the second failure's line is read back from there.
  const prefix = "Also tried \u2014 gemini: ";
  const message = new AllProvidersFailedError(
    [
      { name: "groq", message: "first" },
      { name: "gemini", message: text },
    ],
    false,
  ).message;
  const line = message.split("\n")[1] ?? "";
  emit({ k: "oneLine", in: text, out: line.startsWith(prefix) ? line.slice(prefix.length) : line });
}

// --- Write -----------------------------------------------------------------
const output = `${records
  .map((record) =>
    JSON.stringify(record, (key, value) =>
      typeof value === "number" && !Number.isFinite(value) ? String(value) : value,
    ),
  )
  .join("\n")}\n`;

const counts = {};
for (const record of records) counts[record.k] = (counts[record.k] ?? 0) + 1;
const summary = Object.entries(counts)
  .map(([kind, count]) => `${kind} ${count}`)
  .join(", ");

if (check) {
  // A checkout on Windows has carriage returns at the end of every line.
  const current = readFileSync(outFile, "utf8").replace(/\r\n/g, "\n");
  if (current !== output) {
    console.error(`The AI fixture is out of date (${outFile}). Run: node scripts/gen-ai-fixture.mjs`);
    process.exit(1);
  }
  console.log(`The AI fixture is up to date (${records.length} records: ${summary}).`);
} else {
  writeFileSync(outFile, output);
  console.log(`Wrote ${records.length} records to ${outFile} (${summary}).`);
}
