// Timing a tiny prompt against each model of a provider.
//
// Runs when an API key is tested: for every model the provider lists, send one
// tiny request and record how long the first token took. That number is the
// only thing the Fast / Balanced / Slow labels are based on.
//
// Cost is deliberately tiny (one short prompt, 16 tokens max, sequential with
// a small gap so a free-tier rate limit is not hit by the measurement itself).

import { getProvider, warmProviderConnection } from "./index";
import type { ProviderName } from "./types";
import { speedKey, type ModelSpeed } from "./speed";

const PROMPT = "Reply with the single word: ok";
const MAX_MODELS = 8;
const GAP_MS = 150;

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/**
 * Time to the first token for one model, in whole milliseconds, or null when
 * the model could not answer (bad model id, no text, timeout, rate limit).
 */
export async function measureModelSpeed(
  provider: ProviderName,
  apiKey: string,
  model: string,
  timeoutMs = 8000,
): Promise<number | null> {
  const started = performance.now();
  try {
    const stream = getProvider(provider).streamSolution({
      prompt: PROMPT,
      model,
      apiKey,
      maxTokens: 16,
      // Live answers ask for low reasoning, so the measurement does too.
      reasoningEffort: "low",
      signal: AbortSignal.timeout(timeoutMs),
    });
    for await (const _chunk of stream) {
      // Leaving the loop here closes the stream; only the first token matters.
      return Math.max(1, Math.round(performance.now() - started));
    }
    return null;
  } catch {
    return null;
  }
}

/**
 * Times every model of a provider (at most MAX_MODELS, in listed order) and
 * returns only the models that answered. `onProgress` reports (done, total).
 */
export async function measureProviderModels(
  provider: ProviderName,
  apiKey: string,
  models: string[],
  onProgress?: (done: number, total: number, model: string) => void,
): Promise<ModelSpeed> {
  const list = models.slice(0, MAX_MODELS);
  const out: ModelSpeed = {};
  if (!apiKey.trim() || !list.length) return out;
  warmProviderConnection(provider);
  await sleep(GAP_MS);
  for (let i = 0; i < list.length; i++) {
    onProgress?.(i, list.length, list[i]);
    const ms = await measureModelSpeed(provider, apiKey, list[i]);
    if (ms !== null) out[speedKey(provider, list[i])] = ms;
    onProgress?.(i + 1, list.length, list[i]);
    if (i < list.length - 1) await sleep(GAP_MS);
  }
  return out;
}
