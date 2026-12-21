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
// A safety cap, not a budget: the largest catalog today is OpenRouter's 16
// models. This used to be 8, which silently left half of OpenRouter's models
// unmeasured — they could never be labelled or picked as the fastest.
export const MAX_MODELS = 24;
const GAP_MS = 150;
const TIMEOUT_MS = 8000;

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/**
 * Time to the first token for one model, in whole milliseconds, or null when
 * the model could not answer (bad model id, no text, timeout, rate limit).
 *
 * `signal` stops the measurement at once (the user pressed Stop). The timeout
 * is also enforced here, not only through `signal`: NVIDIA and Anthropic are
 * called through the main-process proxy, which ignores it.
 */
export async function measureModelSpeed(
  provider: ProviderName,
  apiKey: string,
  model: string,
  timeoutMs = TIMEOUT_MS,
  signal?: AbortSignal,
): Promise<number | null> {
  const started = performance.now();
  const timeout = AbortSignal.timeout(timeoutMs);
  const combined = signal ? AbortSignal.any([signal, timeout]) : timeout;
  let guard: ReturnType<typeof setTimeout> | undefined;
  let onStop: (() => void) | undefined;
  try {
    const stream = getProvider(provider).streamSolution({
      prompt: PROMPT,
      model,
      apiKey,
      maxTokens: 16,
      // Live answers ask for low reasoning, so the measurement does too.
      reasoningEffort: "low",
      signal: combined,
    });
    const first = (async (): Promise<number | null> => {
      for await (const _chunk of stream) {
        // Leaving the loop here closes the stream; only the first token matters.
        return Math.max(1, Math.round(performance.now() - started));
      }
      return null;
    })();
    const stopped = new Promise<null>((resolve) => {
      const done = () => resolve(null);
      guard = setTimeout(done, timeoutMs + 250);
      if (signal) {
        onStop = done;
        signal.addEventListener("abort", done, { once: true });
      }
    });
    // Both promises stay handled after the race settles, so a late rejection
    // from the abandoned stream is never reported as unhandled.
    return await Promise.race([first, stopped]);
  } catch {
    return null;
  } finally {
    if (guard) clearTimeout(guard);
    if (onStop) signal?.removeEventListener("abort", onStop);
  }
}

export interface MeasureModelsOptions {
  /** How many times every model is asked. The faster reply counts. Default 1. */
  rounds?: number;
  /** Pause between requests, so the measurement itself is not rate-limited. */
  gapMs?: number;
  timeoutMs?: number;
  /** Stops the run; models not asked yet are left alone. */
  signal?: AbortSignal;
  onProgress?: (done: number, total: number, model: string, round: number) => void;
}

export interface MeasureModelsResult {
  /** The models that answered, with their best time. */
  speed: ModelSpeed;
  answered: string[];
  /**
   * Models that were asked and never answered while others of the same
   * provider did — their stored measurement, if any, is no longer true.
   */
  failed: string[];
  /** Models that were asked at least once (a stop leaves the rest untested). */
  attempted: string[];
  done: number;
  total: number;
  aborted: boolean;
}

function emptyResult(total = 0): MeasureModelsResult {
  return { speed: {}, answered: [], failed: [], attempted: [], done: 0, total, aborted: false };
}

/**
 * Times every model of a provider (at most MAX_MODELS, in listed order).
 *
 * With `rounds` above 1 every model is asked that many times and its best
 * time is kept: the first request to a provider or a model is often slower
 * than the next, and one cold request should not cost a model its place.
 */
export async function measureModels(
  provider: ProviderName,
  apiKey: string,
  models: string[],
  opts: MeasureModelsOptions = {},
): Promise<MeasureModelsResult> {
  const list = models.slice(0, MAX_MODELS);
  const rounds = Math.max(1, Math.floor(opts.rounds ?? 1));
  const gap = Math.max(0, opts.gapMs ?? GAP_MS);
  const out = emptyResult(list.length * rounds);
  const best = out.speed;
  const asked = new Set<string>();
  if (!apiKey.trim() || !list.length) return out;
  warmProviderConnection(provider);
  if (gap) await sleep(gap);
  for (let round = 1; round <= rounds && !out.aborted; round++) {
    for (let i = 0; i < list.length; i++) {
      if (opts.signal?.aborted) {
        out.aborted = true;
        break;
      }
      const model = list[i];
      opts.onProgress?.(out.done, out.total, model, round);
      asked.add(model);
      const ms = await measureModelSpeed(provider, apiKey, model, opts.timeoutMs ?? TIMEOUT_MS, opts.signal);
      const key = speedKey(provider, model);
      if (ms !== null && (best[key] === undefined || ms < best[key])) best[key] = ms;
      out.done += 1;
      opts.onProgress?.(out.done, out.total, model, round);
      if (out.done < out.total && gap && !opts.signal?.aborted) await sleep(gap);
    }
  }
  const key = (model: string) => speedKey(provider, model);
  out.answered = list.filter((m) => best[key(m)] !== undefined);
  out.attempted = list.filter((m) => asked.has(m));
  // When nothing answered at all the run says nothing about any single model
  // (the key was rejected, the network was down, the quota was gone), so no
  // stored measurement is thrown away on that evidence.
  out.failed = out.answered.length
    ? out.attempted.filter((m) => best[key(m)] === undefined)
    : [];
  return out;
}

/**
 * Times every model of a provider once and returns only the models that
 * answered. `onProgress` reports (done, total, model).
 */
export async function measureProviderModels(
  provider: ProviderName,
  apiKey: string,
  models: string[],
  onProgress?: (done: number, total: number, model: string) => void,
): Promise<ModelSpeed> {
  const result = await measureModels(provider, apiKey, models, { onProgress });
  return result.speed;
}
