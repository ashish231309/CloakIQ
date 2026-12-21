import React, { useEffect, useRef } from "react";
import { isQuestion } from "../lib/questionDetector";
import { languageName } from "../lib/languages";
import { otherSpeaker, type SessionMode } from "../lib/mode";
import type { TranscriptSegment } from "../store/useStore";
import { ACCENT, ACCENT_SOFT, HAIRLINE, ON_ACCENT, TEXT, TEXT_2, TEXT_3 } from "../lib/theme";

interface TranscriptPanelProps {
  segments: TranscriptSegment[];
  /** Words still being spoken. */
  partial: string;
  isLiveActive: boolean;
  reconnecting?: boolean;
  /** The transcription language (a Deepgram code; blank = English). */
  language: string;
  /** A job interview or a regular call (changes the speaker label). */
  mode: SessionMode;
  /** Side by side with the answer panel (wide window) or stacked above it. */
  layout: "side" | "stack";
  /** Send what is being said to the AI now (the Ctrl+0 shortcut does the same). */
  onSend: () => void;
  canSend: boolean;
}

/** How many finished lines are drawn; the hook keeps more for export and notes. */
const VISIBLE_LINES = 120;

export const TranscriptPanel: React.FC<TranscriptPanelProps> = ({
  segments, partial, isLiveActive, reconnecting = false, language, mode, layout,
  onSend, canSend,
}) => {
  const listRef = useRef<HTMLDivElement>(null);
  const shown = segments.slice(-VISIBLE_LINES);
  const speaker = otherSpeaker(mode);

  // The list is its own scroll container and is moved directly: scrollIntoView
  // also scrolls whatever encloses it, which can shift the whole overlay when
  // the window is small.
  useEffect(() => {
    const list = listRef.current;
    list?.scrollTo({ top: list.scrollHeight });
  }, [segments.length, partial]);

  return (
    <aside
      data-testid="live-transcript"
      className={
        layout === "side"
          ? "w-[400px] flex-none flex flex-col min-h-0"
          : "flex-none flex flex-col min-h-0 max-h-[38%]"
      }
      style={{
        borderRight: layout === "side" ? `0.5px solid ${HAIRLINE}` : undefined,
        borderBottom: layout === "stack" ? `0.5px solid ${HAIRLINE}` : undefined,
        WebkitAppRegion: "no-drag",
      } as React.CSSProperties}
    >
      <div
        className="flex-none flex items-center justify-between gap-2 px-4 h-9"
        style={{ borderBottom: `0.5px solid ${HAIRLINE}` }}
      >
        <span className="text-[11px] font-semibold uppercase tracking-[0.08em]" style={{ color: TEXT_3 }}>
          Transcript
        </span>
        <div className="flex items-center gap-2 min-w-0">
          <span className="text-[11px] truncate" style={{ color: TEXT_3 }}>{languageName(language)}</span>
          {canSend && (
            <button
              data-testid="transcript-send"
              onClick={onSend}
              title="Send what is being said to the AI now (Ctrl+0)"
              className="shrink-0 px-2.5 h-6 rounded-full text-[10px] font-semibold transition-colors"
              style={{ background: ACCENT, color: ON_ACCENT }}
            >
              Send
            </button>
          )}
        </div>
      </div>

      <div ref={listRef} className="flex-1 min-h-0 overflow-y-auto px-4 py-3 flex flex-col gap-3">
        {shown.map((seg, i) => {
          const question = isQuestion(seg.text);
          const newest = i === shown.length - 1;
          return (
            <div
              key={`${seg.at}-${i}`}
              data-testid="transcript-line"
              className="text-[14px] leading-[1.5]"
              style={{ color: question ? ACCENT : TEXT }}
            >
              <span
                className="text-[10px] font-semibold uppercase tracking-[0.08em] mr-2 align-middle"
                style={{ color: TEXT_3 }}
              >
                {speaker}
              </span>
              {question && (
                <span
                  data-testid="live-question-marker"
                  className="inline-block mr-1.5 px-1 rounded text-[9px] font-bold uppercase tracking-wider align-middle"
                  style={{ color: ACCENT, background: ACCENT_SOFT }}
                >
                  Q
                </span>
              )}
              {/* The newest finished line carries the id the tests read. */}
              <span data-testid={newest ? "live-final" : undefined}>{seg.text}</span>
            </div>
          );
        })}

        {/* Words still being spoken are shown lighter. */}
        {partial && (
          <div data-testid="live-partial" className="text-[14px] leading-[1.5] italic" style={{ color: "rgba(255,255,255,0.36)" }}>
            {partial}
          </div>
        )}

        {isLiveActive && !partial && (
          <p className="text-[13px] italic" style={{ color: TEXT_2 }}>
            {reconnecting ? "Reconnecting…" : `Listening for ${speaker.toLowerCase()}…`}
          </p>
        )}
      </div>
    </aside>
  );
};
