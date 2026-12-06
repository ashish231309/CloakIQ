// Shared by the setup wizard and the Settings panel: time a provider's
// models after its key is tested, store the measurements, and (unless the user
// picked a model by hand) make the fastest good model the live default.

import { useStore } from "../store/useStore";
import { measureProviderModels } from "./ai/measure";
import { pickFastestGood, type ModelSpeed } from "./ai/speed";
import type { ProviderName } from "./ai/types";

export interface TimableProvider {
  id: string;
  models: string[];
  modelQuality?: Record<string, 1 | 2 | 3>;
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
): Promise<ModelSpeed> {
  onProgress?.(`Timing ${p.models.length} models…`);
  let measured: ModelSpeed = {};
  try {
    measured = await measureProviderModels(p.id as ProviderName, apiKey, p.models, (done, total) =>
      onProgress?.(`Timing models… ${done}/${total}`),
    );
  } catch {
    /* timing is best-effort */
  }
  const st = useStore.getState();
  const merged = { ...(st.settings.modelSpeed || {}), ...measured };
  st.updateSettings({ modelSpeed: merged });
  onProgress?.("");
  return merged;
}

/**
 * Makes the fastest measured standard-quality model the live default for `p`
 * when `p` is the active provider and the user never chose a model for it.
 * Returns the new model, or null when nothing changed.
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
