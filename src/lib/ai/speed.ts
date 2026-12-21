// Model speed: measurement keys, bands and labels.
//
// `settings.modelSpeed` maps "provider:model" to the measured time to the
// first token in milliseconds. It is filled in when an API key is tested (see
// measure.ts) and is the only source of the Fast / Balanced / Slow labels —
// nothing here guesses a speed.

import type { ProviderName } from "./types";

export type ModelSpeed = Record<string, number>;

export const FAST_MAX_MS = 800;
export const BALANCED_MAX_MS = 1600;

export type SpeedBand = "fast" | "balanced" | "slow" | "unknown";

export function speedKey(provider: string, model: string): string {
  return `${provider}:${model}`;
}

export function speedBand(ms: number | null | undefined): SpeedBand {
  if (ms === null || ms === undefined || !Number.isFinite(ms)) return "unknown";
  if (ms < FAST_MAX_MS) return "fast";
  if (ms <= BALANCED_MAX_MS) return "balanced";
  return "slow";
}

export function bandLabel(band: SpeedBand): string {
  switch (band) {
    case "fast": return "Fast";
    case "balanced": return "Balanced";
    case "slow": return "Slow";
    default: return "Not measured";
  }
}

/** "Fast · 420 ms" / "Slow · 2.1 s" / "Not measured". */
export function speedLabel(ms: number | null | undefined): string {
  const band = speedBand(ms);
  if (band === "unknown") return bandLabel(band);
  const value = ms! < 1000 ? `${Math.round(ms!)} ms` : `${(ms! / 1000).toFixed(1)} s`;
  return `${bandLabel(band)} · ${value}`;
}

export function getModelSpeed(speed: ModelSpeed | undefined, provider: string, model: string): number | null {
  const v = speed?.[speedKey(provider, model)];
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

export interface ModelGroup {
  label: "Fastest" | "Balanced" | "Most capable";
  models: string[];
}

/**
 * A provider's models in three bands: the lite ones are the Fastest, the
 * standard ones are Balanced, the flagship or router ones are Most capable
 * (the editorial tier table in pages/ApiSetupPage.tsx). Inside a band the
 * measured models come first, fastest first; unmeasured ones keep their listed
 * order at the end. Bands without a model are left out.
 */
export function groupModelsByTier(
  models: string[],
  quality?: Record<string, number>,
  speed?: ModelSpeed,
  provider?: string,
): ModelGroup[] {
  const ms = (model: string) => (provider ? getModelSpeed(speed, provider, model) : null);
  const bands: { label: ModelGroup["label"]; tier: number; models: string[] }[] = [
    { label: "Fastest", tier: 1, models: [] },
    { label: "Balanced", tier: 2, models: [] },
    { label: "Most capable", tier: 3, models: [] },
  ];
  for (const model of models) bands[(quality?.[model] ?? 2) - 1].models.push(model);
  return bands
    .filter((b) => b.models.length > 0)
    .map((b) => ({
      label: b.label,
      models: [...b.models].sort((a, c) => (ms(a) ?? Number.MAX_SAFE_INTEGER) - (ms(c) ?? Number.MAX_SAFE_INTEGER)),
    }));
}

/** True when at least one model of the provider has a measurement. */
export function hasMeasurements(speed: ModelSpeed | undefined, provider: string, models: string[]): boolean {
  return models.some((m) => getModelSpeed(speed, provider, m) !== null);
}

/**
 * The fastest measured model of a provider — what the fallback order uses.
 * Pass `models` to ignore measurements of models that are no longer listed
 * (a retired model must not make its provider look fast).
 */
export function providerSpeed(speed: ModelSpeed | undefined, provider: string, models?: string[]): number | undefined {
  if (!speed) return undefined;
  const prefix = `${provider}:`;
  const listed = models ? new Set(models) : null;
  let best: number | undefined;
  for (const [key, ms] of Object.entries(speed)) {
    if (!key.startsWith(prefix) || !Number.isFinite(ms)) continue;
    if (listed && !listed.has(key.slice(prefix.length))) continue;
    if (best === undefined || ms < best) best = ms;
  }
  return best;
}

/** How long a measurement is trusted when it decides which model answers. */
export const MEASUREMENT_MAX_AGE_MS = 7 * 24 * 60 * 60 * 1000;

/**
 * The measurements that are recent enough to pick a model from.
 *
 * `at` holds the time each "provider:model" was last measured (epoch ms). A
 * measurement without a time — saved by an older version, or for a model that
 * has since been retired — is not fresh: models die quietly, and a provider
 * that answers in someone else's place must not be sent to a model that was
 * only fast weeks ago.
 */
export function freshSpeed(
  speed: ModelSpeed | undefined,
  at: Record<string, number> | undefined,
  now = Date.now(),
  maxAgeMs = MEASUREMENT_MAX_AGE_MS,
): ModelSpeed {
  const out: ModelSpeed = {};
  if (!speed || !at) return out;
  for (const [key, ms] of Object.entries(speed)) {
    const measuredAt = at[key];
    if (typeof ms !== "number" || !Number.isFinite(ms)) continue;
    if (typeof measuredAt !== "number" || !Number.isFinite(measuredAt)) continue;
    if (now - measuredAt > maxAgeMs) continue;
    out[key] = ms;
  }
  return out;
}

/** One measured model of one provider, with its quality tier. */
export interface RankedModel {
  provider: string;
  model: string;
  ms: number;
  /** 1 = lite, 2 = standard, 3 = flagship or router (see catalog.ts). */
  tier: number;
}

export interface RankableProvider {
  id: string;
  models: string[];
  modelQuality?: Record<string, number>;
}

/** Every measured model of the given providers, fastest first. */
export function rankMeasuredModels(providers: RankableProvider[], speed: ModelSpeed | undefined): RankedModel[] {
  const out: RankedModel[] = [];
  for (const p of providers) {
    for (const model of p.models) {
      const ms = getModelSpeed(speed, p.id, model);
      if (ms !== null) out.push({ provider: p.id, model, ms, tier: p.modelQuality?.[model] ?? 2 });
    }
  }
  // A stable sort: equal times keep the order the providers were given in.
  return out.sort((a, b) => a.ms - b.ms);
}

/**
 * The fastest model across several providers, by the same rule as
 * pickFastestGood: standard-quality models first, and only when none of those
 * was measured does a lite or flagship model count.
 */
export function pickFastestOverall(providers: RankableProvider[], speed: ModelSpeed | undefined): RankedModel | null {
  const ranked = rankMeasuredModels(providers, speed);
  const standard = ranked.filter((r) => r.tier === 2);
  return (standard.length ? standard : ranked)[0] ?? null;
}

/**
 * The "fastest good" default: the fastest measured model among the provider's
 * standard-quality models.
 *
 * `quality` is an editorial tier per model — 1 = lite/tiny, 2 = standard,
 * 3 = flagship or a router ("Auto"). The default must not be a lite model
 * (too weak for interview answers) and must not be a router, so only tier 2
 * competes; if none of those has been measured, any measured model is used.
 * The tier table is MODEL_QUALITY in catalog.ts and is meant to be confirmed
 * with the ten-question blind comparison.
 */
export function pickFastestGood(
  provider: string,
  models: string[],
  speed: ModelSpeed | undefined,
  quality?: Record<string, number>,
): string | null {
  const measured = models
    .map((model) => ({ model, ms: getModelSpeed(speed, provider, model) }))
    .filter((x): x is { model: string; ms: number } => x.ms !== null);
  if (!measured.length) return null;
  const standard = measured.filter((x) => (quality?.[x.model] ?? 2) === 2);
  const pool = standard.length ? standard : measured;
  return pool.reduce((best, x) => (x.ms < best.ms ? x : best)).model;
}

/** Measured models of a provider, fastest first. */
export function rankedModels(provider: string, models: string[], speed: ModelSpeed | undefined): { model: string; ms: number | null }[] {
  return models
    .map((model) => ({ model, ms: getModelSpeed(speed, provider, model) }))
    .sort((a, b) => (a.ms ?? Number.MAX_SAFE_INTEGER) - (b.ms ?? Number.MAX_SAFE_INTEGER));
}

export function isProviderName(name: string): name is ProviderName {
  return ["groq", "gemini", "openrouter", "nvidia", "openai", "anthropic", "grok"].includes(name);
}
