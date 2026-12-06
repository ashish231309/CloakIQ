// Every answer of the session in one list: search, marks, click to jump.

import React, { useEffect, useMemo, useRef, useState } from "react";
import { MAX_MARKS, answerSnippet, canMark, filterAnswers, type PickerItem } from "../lib/answerPicker";
import { ACCENT, ACCENT_SOFT, ON_ACCENT } from "../lib/theme";

interface AnswerPickerProps {
  open: boolean;
  items: PickerItem[];
  activeId: string | null;
  onClose: () => void;
  onJump: (id: string) => void;
  onToggleMark: (id: string) => void;
}

export const AnswerPicker: React.FC<AnswerPickerProps> = ({ open, items, activeId, onClose, onJump, onToggleMark }) => {
  const [query, setQuery] = useState("");
  const [markedOnly, setMarkedOnly] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setMarkedOnly(false);
    // Focus the search box once the list is on screen.
    const t = window.setTimeout(() => inputRef.current?.focus(), 0);
    return () => window.clearTimeout(t);
  }, [open]);

  const visible = useMemo(() => filterAnswers(items, query, markedOnly), [items, query, markedOnly]);
  const markedCount = items.filter((i) => i.marked).length;
  const marksLeft = MAX_MARKS - markedCount;

  if (!open) return null;

  return (
    <div
      data-testid="answer-picker"
      className="absolute inset-0 z-30 flex flex-col"
      style={{ background: "#0c0c0e", borderBottom: "0.5px solid rgba(255,255,255,0.08)" }}
    >
      {/* Header: search, marked filter, close */}
      <div className="flex items-center gap-2 px-3 py-2.5" style={{ borderBottom: "0.5px solid rgba(255,255,255,0.08)" }}>
        <input
          ref={inputRef}
          data-testid="answer-search"
          type="text"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } }}
          placeholder="Search questions and answers…"
          className="flex-1 min-w-0 rounded-full px-3 py-1.5 text-[12px] text-white/90 placeholder:text-white/30 focus:outline-none"
          style={{ background: "rgba(255,255,255,0.05)", border: "0.5px solid rgba(255,255,255,0.12)" }}
        />
        <button
          data-testid="answer-marked-only"
          aria-pressed={markedOnly}
          onClick={() => setMarkedOnly((v) => !v)}
          title="Show only marked answers"
          className="shrink-0 px-2.5 h-7 rounded-full text-[10px] font-semibold transition-colors"
          style={markedOnly ? { background: ACCENT, color: ON_ACCENT } : { border: "0.5px solid rgba(255,255,255,0.12)", color: "rgba(255,255,255,0.6)" }}
        >
          ★ {markedCount}
        </button>
        <button
          data-testid="answer-picker-close"
          onClick={onClose}
          title="Close"
          className="shrink-0 w-7 h-7 flex items-center justify-center rounded-full text-white/40 hover:text-white/80 hover:bg-white/[0.06] transition-colors"
        >✕</button>
      </div>

      {/* List */}
      <div className="flex-1 min-h-0 overflow-y-auto px-2 py-2 flex flex-col gap-1" style={{ scrollbarWidth: "thin" } as React.CSSProperties}>
        {visible.length === 0 && (
          <p className="text-[11px] text-white/30 font-sans text-center py-8">
            {items.length === 0 ? "No answers yet." : markedOnly && !query ? "No marked answers." : "Nothing matches that search."}
          </p>
        )}
        {visible.map((item) => {
          const index = items.indexOf(item);
          const on = item.id === activeId;
          const starDisabled = !item.marked && marksLeft <= 0;
          return (
            <div
              key={item.id}
              data-testid="answer-row"
              className="group flex items-start gap-2 rounded-[16px] px-3 py-2 transition-colors"
              style={on ? { background: "rgba(255,255,255,0.07)", border: `0.5px solid ${ACCENT}` } : { border: "0.5px solid rgba(255,255,255,0.06)" }}
            >
              <button
                onClick={() => { onJump(item.id); onClose(); }}
                className="flex-1 min-w-0 text-left outline-none"
              >
                <p className="text-[9px] font-bold uppercase tracking-wider text-white/30">
                  Q{index + 1}
                  {item.pending ? " · forming" : item.streaming ? " · answering" : ""}
                </p>
                <p className="text-[13px] font-medium text-white/90 truncate">{item.question || "Screen Analysis"}</p>
                <p className="text-[11px] text-white/45 truncate">{item.answer ? answerSnippet(item.answer) : "—"}</p>
              </button>
              <button
                data-testid="answer-mark"
                aria-pressed={item.marked}
                disabled={starDisabled}
                title={item.marked ? "Remove mark" : starDisabled ? `Up to ${MAX_MARKS} marks` : "Mark as important"}
                onClick={() => onToggleMark(item.id)}
                className={`shrink-0 w-6 h-6 rounded-full text-[12px] leading-none transition-colors disabled:opacity-25 disabled:cursor-not-allowed`}
                style={item.marked ? { color: ACCENT, background: ACCENT_SOFT } : { color: "rgba(255,255,255,0.3)" }}
              >★</button>
            </div>
          );
        })}
      </div>

      {/* Footer: the mark limit */}
      <div className="px-3 py-1.5 flex items-center justify-between" style={{ borderTop: "0.5px solid rgba(255,255,255,0.08)" }}>
        <span className="text-[9.5px] text-white/30 font-sans">
          {visible.length} of {items.length} answer{items.length === 1 ? "" : "s"}
        </span>
        <span data-testid="answer-marks-left" className="text-[9.5px] text-white/30 font-sans">
          {marksLeft > 0 ? `${marksLeft} mark${marksLeft === 1 ? "" : "s"} left` : `All ${MAX_MARKS} marks used`}
        </span>
      </div>
    </div>
  );
};

export { canMark };
