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

/** The fastest measured model of a provider — what the fallback order uses. */
export function providerSpeed(speed: ModelSpeed | undefined, provider: string): number | undefined {
  if (!speed) return undefined;
  const prefix = `${provider}:`;
  let best: number | undefined;
  for (const [key, ms] of Object.entries(speed)) {
    if (!key.startsWith(prefix) || !Number.isFinite(ms)) continue;
    if (best === undefined || ms < best) best = ms;
  }
  return best;
}

/**
 * The "fastest good" default: the fastest measured model among the provider's
 * standard-quality models.
 *
 * `quality` is an editorial tier per model — 1 = lite/tiny, 2 = standard,
 * 3 = flagship or a router ("Auto"). The default must not be a lite model
 * (too weak for interview answers) and must not be a router, so only tier 2
 * competes; if none of those has been measured, any measured model is used.
 * The tier table lives with the model lists in pages/ApiSetupPage.tsx and is
 * meant to be confirmed with the ten-question blind comparison.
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
