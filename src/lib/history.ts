// Shared helpers for editing the saved interview history (electron-store).

import { useStore, type Solution } from "../store/useStore";

/**
 * Applies `patch` to the saved session that started at `timestamp` (the session
 * start time, which is unique per session) and saves the list back. Also keeps
 * the in-memory list in step, so an open History view shows the change.
 * Returns false when the session is not in the saved list (nothing to patch).
 */
export async function patchHistoryEntry(timestamp: number, patch: Partial<Solution>): Promise<boolean> {
  try {
    const h = await window.cloakiq.getHistory();
    const entry = h.find((x: Solution) => x.timestamp === timestamp);
    if (!entry) return false;
    Object.assign(entry, patch);
    await window.cloakiq.saveHistory(h);
    useStore.getState().setHistory(h);
    return true;
  } catch {
    return false;
  }
}
