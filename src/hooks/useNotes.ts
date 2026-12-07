// The actions behind the AI notes: write them when a call ends,
// regenerate them, clear them. Shared by the interview screen (which ends the
// call) and the home screen (which shows the notes afterwards).

import { useCallback } from "react";
import { EMPTY_NOTES, useStore, type TranscriptSegment } from "../store/useStore";
import { requestNotes, wantsNotes, type NotesMode } from "../lib/notes";
import { activeProviderKey } from "../lib/providerState";
import { patchHistoryEntry } from "../lib/history";

export function useNotesActions() {
  /**
   * Called when a call ends. `timestamp` is the session start time of the
   * history entry the notes belong to (null when the call was not saved).
   * Does nothing for a call that was too short to have notes.
   */
  const generate = useCallback(async (segments: TranscriptSegment[], mode: NotesMode, timestamp: number | null) => {
    const snapshot = segments.slice();
    if (!wantsNotes(snapshot)) return;
    const { settings, setNotes } = useStore.getState();
    setNotes({ status: "generating", text: "", error: "", transcript: snapshot, mode, timestamp });
    if (!activeProviderKey(settings)) {
      // No key: the transcript is still saved with the call, the notes are not.
      setNotes({ status: "skipped" });
      return;
    }
    try {
      const text = await requestNotes(useStore.getState().settings, snapshot, mode);
      setNotes({ status: "ready", text, error: "" });
      if (timestamp != null) await patchHistoryEntry(timestamp, { notes: text });
    } catch (err) {
      setNotes({ status: "error", error: err instanceof Error ? err.message : "The request failed." });
    }
  }, []);

  const regenerate = useCallback(async () => {
    const { notes } = useStore.getState();
    await generate(notes.transcript, notes.mode, notes.timestamp);
  }, [generate]);

  const clear = useCallback(() => {
    const { notes, setNotes } = useStore.getState();
    if (notes.timestamp != null) void patchHistoryEntry(notes.timestamp, { notes: undefined });
    setNotes(EMPTY_NOTES);
  }, []);

  return { generate, regenerate, clear };
}
