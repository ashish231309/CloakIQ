// Speed bands, labels and the "fastest good" default.
import test from "node:test";
import assert from "node:assert/strict";
import {
  BALANCED_MAX_MS,
  FAST_MAX_MS,
  MEASUREMENT_MAX_AGE_MS,
  freshSpeed,
  getModelSpeed,
  groupModelsByTier,
  hasMeasurements,
  pickFastestGood,
  pickFastestOverall,
  providerSpeed,
  rankMeasuredModels,
  rankedModels,
  speedBand,
  speedKey,
  speedLabel,
} from "../../src/lib/ai/speed";

test("bands: Fast under 800 ms, Balanced 800–1600 ms, Slow over 1600 ms", () => {
  assert.equal(FAST_MAX_MS, 800);
  assert.equal(BALANCED_MAX_MS, 1600);
  assert.equal(speedBand(420), "fast");
  assert.equal(speedBand(799), "fast");
  assert.equal(speedBand(800), "balanced");
  assert.equal(speedBand(1600), "balanced");
  assert.equal(speedBand(1601), "slow");
  assert.equal(speedBand(null), "unknown");
  assert.equal(speedBand(undefined), "unknown");
});

test("labels show the measured value", () => {
  assert.equal(speedLabel(420), "Fast · 420 ms");
  assert.equal(speedLabel(1200), "Balanced · 1.2 s");
  assert.equal(speedLabel(2100), "Slow · 2.1 s");
  assert.equal(speedLabel(null), "Not measured");
});

test("keys are provider:model", () => {
  assert.equal(speedKey("groq", "openai/gpt-oss-20b"), "groq:openai/gpt-oss-20b");
  const speed = { "groq:openai/gpt-oss-120b": 900, "groq:openai/gpt-oss-20b": 420, "gemini:gemini-3.6-flash": 700 };
  assert.equal(getModelSpeed(speed, "groq", "openai/gpt-oss-20b"), 420);
  assert.equal(getModelSpeed(speed, "groq", "missing"), null);
  assert.equal(getModelSpeed(undefined, "groq", "x"), null);
  assert.equal(providerSpeed(speed, "groq"), 420);
  assert.equal(providerSpeed(speed, "openai"), undefined);
});

test("the fastest good default is the fastest measured standard-quality model", () => {
  const models = ["openai/gpt-oss-120b", "openai/gpt-oss-20b"];
  const speed = { "groq:openai/gpt-oss-120b": 900, "groq:openai/gpt-oss-20b": 420 };
  assert.equal(pickFastestGood("groq", models, speed), "openai/gpt-oss-20b");
  assert.equal(pickFastestGood("groq", models, {}), null);
  assert.equal(pickFastestGood("groq", models, undefined), null);
});

test("a lite model is never the default, however fast it is", () => {
  const models = ["gemini-3.6-flash", "gemini-3.8-flash", "gemini-3.1-flash-lite"];
  const quality = { "gemini-3.6-flash": 2 as const, "gemini-3.8-flash": 2 as const, "gemini-3.1-flash-lite": 1 as const };
  const speed = {
    "gemini:gemini-3.6-flash": 900,
    "gemini:gemini-3.8-flash": 1100,
    "gemini:gemini-3.1-flash-lite": 300,
  };
  assert.equal(pickFastestGood("gemini", models, speed, quality), "gemini-3.6-flash");
});

test("a router such as Auto is not picked as the default", () => {
  const models = ["openrouter/auto", "google/gemma-4-31b-it:free"];
  const quality = { "openrouter/auto": 3 as const };
  const speed = { "openrouter:openrouter/auto": 500, "openrouter:google/gemma-4-31b-it:free": 800 };
  assert.equal(pickFastestGood("openrouter", models, speed, quality), "google/gemma-4-31b-it:free");
});

test("when no standard model was measured, the fastest measured one is used", () => {
  const models = ["a", "b"];
  const quality = { a: 1 as const, b: 3 as const };
  const speed = { "p:a": 900, "p:b": 700 };
  assert.equal(pickFastestGood("p", models, speed, quality), "b");
});

test("rankedModels puts the fastest first and unmeasured last", () => {
  const ranked = rankedModels("groq", ["m1", "m2", "m3"], { "groq:m2": 300, "groq:m1": 900 });
  assert.deepEqual(ranked, [{ model: "m2", ms: 300 }, { model: "m1", ms: 900 }, { model: "m3", ms: null }]);
});

// The model picker's three bands.
test("models are grouped into Fastest, Balanced and Most capable", () => {
  const models = ["flagship", "standard-a", "lite", "standard-b", "router"];
  const quality = { flagship: 3, "standard-a": 2, lite: 1, "standard-b": 2, router: 3 };
  const speed = { "p:flagship": 1500, "p:standard-a": 900, "p:lite": 300, "p:standard-b": 700 };
  const groups = groupModelsByTier(models, quality, speed, "p");
  assert.deepEqual(groups.map((g) => g.label), ["Fastest", "Balanced", "Most capable"]);
  // Inside a band the fastest measured model comes first.
  assert.deepEqual(groups[0].models, ["lite"]);
  assert.deepEqual(groups[1].models, ["standard-b", "standard-a"]);
  assert.deepEqual(groups[2].models, ["flagship", "router"]);
});

test("a band without a model is left out, and unlisted models count as Balanced", () => {
  const groups = groupModelsByTier(["a", "b"], { a: 1 });
  assert.deepEqual(groups, [{ label: "Fastest", models: ["a"] }, { label: "Balanced", models: ["b"] }]);
  assert.deepEqual(groupModelsByTier([]), []);
});

test("unmeasured models keep their listed order behind the measured ones", () => {
  const speed = { "p:b": 800 };
  const groups = groupModelsByTier(["a", "b", "c"], undefined, speed, "p");
  assert.deepEqual(groups, [{ label: "Balanced", models: ["b", "a", "c"] }]);
});

test("grouping only applies once something has been measured", () => {
  const speed = { "p:a": 500, "q:a": 700 };
  assert.equal(hasMeasurements(speed, "p", ["a", "b"]), true);
  assert.equal(hasMeasurements(speed, "q", ["b"]), false);
  assert.equal(hasMeasurements(undefined, "p", ["a"]), false);
});

test("providerSpeed ignores models that are no longer listed", () => {
  const speed = { "groq:retired": 100, "groq:openai/gpt-oss-20b": 420 };
  assert.equal(providerSpeed(speed, "groq"), 100);
  assert.equal(providerSpeed(speed, "groq", ["openai/gpt-oss-120b", "openai/gpt-oss-20b"]), 420);
  assert.equal(providerSpeed(speed, "groq", ["openai/gpt-oss-120b"]), undefined);
});

test("only a recent, dated measurement is fresh", () => {
  const now = 1_000_000_000;
  const speed = { "p:a": 100, "p:b": 200, "p:c": 300, "p:d": 400 };
  const at = { "p:a": now, "p:b": now - MEASUREMENT_MAX_AGE_MS - 1, "p:c": now - MEASUREMENT_MAX_AGE_MS };
  // p:d has no date at all: it was saved by an older version, or is not a model.
  assert.deepEqual(freshSpeed(speed, at, now), { "p:a": 100, "p:c": 300 });
  assert.deepEqual(freshSpeed(speed, undefined, now), {});
  assert.deepEqual(freshSpeed(undefined, at, now), {});
  assert.deepEqual(freshSpeed(speed, at, now, 24 * 60 * 60 * 1000), { "p:a": 100 });
});

const TWO_PROVIDERS = [
  { id: "groq", models: ["a", "b"] },
  { id: "gemini", models: ["x", "y"], modelQuality: { x: 2, y: 1 } },
];

test("every measured model of several providers is ranked, fastest first", () => {
  const speed = { "groq:a": 900, "groq:b": 300, "gemini:x": 600, "gemini:y": 200, "openai:z": 10 };
  assert.deepEqual(rankMeasuredModels(TWO_PROVIDERS, speed), [
    { provider: "gemini", model: "y", ms: 200, tier: 1 },
    { provider: "groq", model: "b", ms: 300, tier: 2 },
    { provider: "gemini", model: "x", ms: 600, tier: 2 },
    { provider: "groq", model: "a", ms: 900, tier: 2 },
  ]);
  assert.deepEqual(rankMeasuredModels(TWO_PROVIDERS, {}), []);
});

test("the fastest overall is the fastest standard-quality model across providers", () => {
  // Gemini's y is faster, but it is a lite model.
  const speed = { "groq:a": 900, "groq:b": 300, "gemini:x": 600, "gemini:y": 200 };
  assert.deepEqual(pickFastestOverall(TWO_PROVIDERS, speed), { provider: "groq", model: "b", ms: 300, tier: 2 });
  // Equal times keep the order the providers were given in.
  assert.equal(pickFastestOverall(TWO_PROVIDERS, { "groq:b": 300, "gemini:x": 300 })?.provider, "groq");
  // With no standard model measured, the fastest measured model counts.
  assert.equal(pickFastestOverall(TWO_PROVIDERS, { "gemini:y": 200 })?.model, "y");
  assert.equal(pickFastestOverall(TWO_PROVIDERS, {}), null);
  assert.equal(pickFastestOverall([], speed), null);
});
