// The AI notes written after a call: shown on the home screen while they
// are being written and once they are ready, with regenerate and clear.

import React from "react";
import type { NotesState } from "../store/useStore";

const INK = "#15162b";
const SUBTLE = "#6b7280";
const BORDER = "#e8e8ee";
const SURFACE = "#f7f7fa";
const ACCENT = "#5b5da8";

/** A small markdown reader for the notes: "## " headings, "- " and "1. " lists. */
export const NotesBody: React.FC<{ text: string }> = ({ text }) => {
  const blocks: React.ReactNode[] = [];
  const lines = text.split("\n");
  let list: { ordered: boolean; items: string[] } | null = null;
  const flush = (key: string) => {
    if (!list) return;
    const items = list.items.map((item, i) => (
      <li key={i} className="leading-relaxed">{item}</li>
    ));
    blocks.push(
      list.ordered
        ? <ol key={key} className="list-decimal pl-4 flex flex-col gap-1">{items}</ol>
        : <ul key={key} className="list-disc pl-4 flex flex-col gap-1">{items}</ul>,
    );
    list = null;
  };
  lines.forEach((raw, i) => {
    const line = raw.trim();
    if (!line) { flush(`l${i}`); return; }
    const heading = line.match(/^#{1,6}\s+(.*)$/);
    if (heading) {
      flush(`l${i}`);
      blocks.push(
        <p key={`h${i}`} className="text-[10px] font-black uppercase tracking-[0.12em] mt-2 first:mt-0" style={{ color: ACCENT }}>
          {heading[1].replace(/[*_`]/g, "")}
        </p>,
      );
      return;
    }
    const bullet = line.match(/^[-*•]\s+(.*)$/);
    const numbered = line.match(/^\d+[.)]\s+(.*)$/);
    if (bullet || numbered) {
      const ordered = !!numbered;
      if (list && list.ordered !== ordered) flush(`l${i}`);
      if (!list) list = { ordered, items: [] };
      list.items.push((bullet ?? numbered)![1]);
      return;
    }
    flush(`l${i}`);
    blocks.push(<p key={`p${i}`} className="leading-relaxed">{line}</p>);
  });
  flush("end");
  return <div className="flex flex-col gap-1.5 text-[11.5px]" style={{ color: "#374151" }}>{blocks}</div>;
};

interface NotesPanelProps {
  notes: NotesState;
  onRegenerate: () => void;
  onClear: () => void;
  /** Compact rendering for the history view. */
  embedded?: boolean;
}

export const NotesPanel: React.FC<NotesPanelProps> = ({ notes, onRegenerate, onClear, embedded = false }) => {
  if (notes.status === "idle") return null;
  const busy = notes.status === "generating";

  return (
    <div
      data-testid="notes-panel"
      data-status={notes.status}
      className={embedded ? "flex flex-col gap-2" : "rounded-2xl px-3.5 py-3 flex flex-col gap-2"}
      style={embedded ? undefined : { background: "#ffffff", border: `1px solid ${BORDER}` }}
    >
      <div className="flex items-center justify-between gap-2">
        <p className="text-[11px] font-bold flex items-center gap-1.5" style={{ color: INK }}>
          <span>📝</span>
          <span>Notes from your call</span>
          {busy && <span className="text-[10px] font-medium" style={{ color: SUBTLE }}>· writing…</span>}
        </p>
        <div className="flex items-center gap-1.5">
          {(notes.status === "ready" || notes.status === "error") && (
            <button
              data-testid="notes-regenerate"
              onClick={onRegenerate}
              className="px-2 py-1 rounded-lg text-[10px] font-bold transition-colors hover:bg-[#f2f3f6]"
              style={{ color: ACCENT }}
            >
              ↻ Regenerate
            </button>
          )}
          {!busy && (
            <button
              data-testid="notes-clear"
              onClick={onClear}
              className="px-2 py-1 rounded-lg text-[10px] font-bold transition-colors hover:bg-[#f2f3f6]"
              style={{ color: SUBTLE }}
            >
              Clear
            </button>
          )}
        </div>
      </div>

      {busy && (
        <p className="text-[11px] leading-snug" style={{ color: SUBTLE }}>
          Reading the transcript and writing your notes. They are saved with this call in History.
        </p>
      )}
      {notes.status === "ready" && (
        <div data-testid="notes-text" className="max-h-[260px] overflow-y-auto pr-1" style={{ scrollbarWidth: "thin" } as React.CSSProperties}>
          <NotesBody text={notes.text} />
        </div>
      )}
      {notes.status === "error" && (
        <p className="text-[11px] leading-snug" style={{ color: "#dc2626" }}>
          Could not write the notes: {notes.error}
        </p>
      )}
      {notes.status === "skipped" && (
        <p className="text-[11px] leading-snug" style={{ color: SUBTLE }}>
          No AI key is set up, so no notes were written. The transcript was still saved with this call.
        </p>
      )}
    </div>
  );
};

export const NOTES_SURFACE = { INK, SUBTLE, BORDER, SURFACE, ACCENT };
