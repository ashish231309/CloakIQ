// Shared by the setup wizard and the Settings panel: time a provider's
// models after its key is tested, store the measurements, and (unless the user
// picked a model by hand) make the fastest good model the live default.
//
// It also holds the opt-in benchmark that times every model of every provider
// that has a key, so the app can make the fastest one the default.

import { useStore } from "../store/useStore";
import { MAX_MODELS, measureModels, type MeasureModelsResult } from "./ai/measure";
import { pickFastestGood, pickFastestOverall, rankMeasuredModels, speedKey, type ModelSpeed, type RankedModel } from "./ai/speed";
import { withoutDisabled } from "./providerState";
import type { ProviderName } from "./ai/types";

export interface TimableProvider {
  id: string;
  models: string[];
  modelQuality?: Record<string, 1 | 2 | 3>;
}

export interface TimingResult {
  /** Everything stored after this run, for labels and the picker. */
  speed: ModelSpeed;
  /** Only what this run measured — what the default may be chosen from. */
  measured: ModelSpeed;
}

/**
 * Stores one provider's measurements. A model that was asked and did not
 * answer while its siblings did loses its old measurement: a model that has
 * been retired must not stay "the fastest" on the strength of a number from
 * when it still worked.
 */
function recordMeasurements(provider: string, result: MeasureModelsResult): void {
  const st = useStore.getState();
  const speed = { ...(st.settings.modelSpeed || {}) };
  const at = { ...(st.settings.modelSpeedAt || {}) };
  const now = Date.now();
  for (const model of result.answered) {
    const key = speedKey(provider, model);
    speed[key] = result.speed[key];
    at[key] = now;
  }
  for (const model of result.failed) {
    const key = speedKey(provider, model);
    delete speed[key];
    delete at[key];
  }
  st.updateSettings({ modelSpeed: speed, modelSpeedAt: at });
}

/**
 * Times a tiny prompt against every model of `p`, merges the result into
 * settings.modelSpeed and returns the merged map. Best-effort: a model that
 * cannot answer simply gets no measurement and no label.
 */
export async function timeProviderModels(
  p: TimableProvider,
  apiKey: string,
  onProgress?: (text: string) => void,
): Promise<TimingResult> {
  const count = Math.min(p.models.length, MAX_MODELS);
  onProgress?.(`Timing ${count} model${count === 1 ? "" : "s"}…`);
  let result: MeasureModelsResult = { speed: {}, answered: [], failed: [], attempted: [], done: 0, total: 0, aborted: false };
  try {
    result = await measureModels(p.id as ProviderName, apiKey, p.models, {
      onProgress: (done, total) => onProgress?.(`Timing models… ${done}/${total}`),
    });
  } catch {
    /* timing is best-effort */
  }
  recordMeasurements(p.id, result);
  onProgress?.("");
  return { speed: useStore.getState().settings.modelSpeed || {}, measured: result.speed };
}

/**
 * Makes the fastest measured standard-quality model the live default for `p`
 * when `p` is the active provider and the user never chose a model for it.
 * `speed` should hold what was just measured for `p`. Returns the new model,
 * or null when nothing changed.
 */
export function applyFastestDefault(p: TimableProvider, speed: ModelSpeed): string | null {
  const st = useStore.getState();
  if (st.settings.activeProvider !== p.id) return null;
  if (st.settings.modelChosen?.[p.id]) return null;
  const fastest = pickFastestGood(p.id, p.models, speed, p.modelQuality);
  if (!fastest || fastest === st.settings.activeModel) return null;
  st.updateSettings({ activeModel: fastest });
  return fastest;
}

/** Records that the user picked `model` for `p` by hand. */
export function markModelChosen(p: { id: string }): void {
  const st = useStore.getState();
  st.updateSettings({ modelChosen: { ...(st.settings.modelChosen || {}), [p.id]: true } });
}

export interface BenchmarkProgress {
  round: number;
  rounds: number;
  /** Requests finished so far, across all providers. */
  done: number;
  total: number;
  provider: string;
  model: string;
}

export interface BenchmarkOutcome {
  /** False when the user stopped the run; the default is then left alone. */
  completed: boolean;
  providers: number;
  /** Models that were asked at least once. */
  models: number;
  /** Models that answered. */
  answered: number;
  /** What was measured in this run, fastest first. */
  ranked: RankedModel[];
  /** The model that is now the default (null when nothing was chosen). */
  winner: RankedModel | null;
}

export interface BenchmarkOptions {
  /** How many times every model is asked. Default 2. */
  rounds?: number;
  /** Pause between requests. Default 150 ms. */
  gapMs?: number;
  signal?: AbortSignal;
  onProgress?: (progress: BenchmarkProgress) => void;
}

/**
 * Times every model of every provider in `providers` that has a key in
 * `apiKeys`, stores the measurements, and — when the run completes — makes
 * the fastest standard-quality model the default provider and model.
 *
 * Nothing else changes: auto-switch on errors keeps working as before, so a
 * failure of the new default is still answered by another Ready provider.
 * A stopped run stores what was measured but leaves the default alone,
 * because a provider that was not tested yet cannot be compared.
 */
export async function benchmarkAllProviders(
  providers: TimableProvider[],
  apiKeys: Record<string, string>,
  opts: BenchmarkOptions = {},
): Promise<BenchmarkOutcome> {
  const rounds = Math.max(1, Math.floor(opts.rounds ?? 2));
  const targets = providers.filter((p) => !!apiKeys[p.id]?.trim());
  const total = targets.reduce((n, p) => n + Math.min(p.models.length, MAX_MODELS) * rounds, 0);
  const measured: ModelSpeed = {};
  let done = 0;
  let models = 0;
  let answered = 0;
  let completed = true;

  for (const p of targets) {
    let result: MeasureModelsResult = { speed: {}, answered: [], failed: [], attempted: [], done: 0, total: 0, aborted: false };
    try {
      result = await measureModels(p.id as ProviderName, apiKeys[p.id], p.models, {
        rounds,
        gapMs: opts.gapMs,
        signal: opts.signal,
        onProgress: (providerDone, _providerTotal, model, round) =>
          opts.onProgress?.({ round, rounds, done: done + providerDone, total, provider: p.id, model }),
      });
    } catch {
      /* a provider that cannot be measured is simply not ranked */
    }
    recordMeasurements(p.id, result);
    Object.assign(measured, result.speed);
    done += result.done;
    models += result.attempted.length;
    answered += result.answered.length;
    if (result.aborted || opts.signal?.aborted) {
      completed = false;
      break;
    }
  }

  const ranked = rankMeasuredModels(targets, measured);
  const winner = completed ? pickFastestOverall(targets, measured) : null;
  if (winner) {
    const st = useStore.getState();
    st.updateSettings({
      activeProvider: winner.provider as ProviderName,
      activeModel: winner.model,
      // A provider that was deactivated is never tested (the caller leaves it
      // out), so this only ever clears a stale entry.
      disabledProviders: withoutDisabled(st.settings, winner.provider),
      // The app picked the model, not the user: later timings may replace it.
      modelChosen: { ...(st.settings.modelChosen || {}), [winner.provider]: false },
    });
  }
  return { completed, providers: targets.length, models, answered, ranked, winner };
}
