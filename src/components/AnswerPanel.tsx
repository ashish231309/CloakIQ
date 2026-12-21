import React, { useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { AnswerSections } from "./AnswerSections";
import { SolutionCard } from "./SolutionCard";
import { CloakLogo } from "./CloakLogo";
import type { ParsedAnswer } from "../lib/answerSections";
import { latencyFooter } from "../lib/latency";
import type { AnswerVote, LatencyRecord } from "../store/useStore";
import { ANSWER_FONT_SIZES, type AnswerFontSize } from "../store/useStore";
import { otherSpeaker, type SessionMode } from "../lib/mode";
import { ACCENT, ACCENT_SOFT, HAIRLINE, ON_ACCENT, RED, SURFACE_2, TEXT, TEXT_2, TEXT_3 } from "../lib/theme";

export type InterviewTab = "ai" | "screen" | "chat";

/** One question and its answer. The page is created the moment the question is
 *  known and filled in as the answer streams, so a new answer never has to
 *  overwrite the one already on screen. */
export interface AnswerPage {
  id: string;
  question: string; // "" hides the question box (screen analysis)
  answer: string;
  streaming: boolean;
  kind: "live" | "screen" | "follow-up";
  /** Filled in as the answer arrives; drives the footer line. */
  latency?: LatencyRecord;
  /** The question is still being formed; no answer has been requested yet. */
  pending?: boolean;
  /** The user's verdict on this answer (stored with the session). */
  vote?: AnswerVote;
  /** Marked as important in the answer picker. */
  marked?: boolean;
}

/** A small copy button for the question and for the finished answer. */
export const CopyButton: React.FC<{ text: string }> = ({ text }) => {
  const [copied, setCopied] = useState(false);
  return (
    <button
      onClick={async () => {
        try { await navigator.clipboard.writeText(text); setCopied(true); setTimeout(() => setCopied(false), 2000); } catch {}
      }}
      className="flex items-center gap-1 px-2 h-6 rounded-full text-[10px] font-medium transition-colors"
      style={{ color: copied ? ACCENT : TEXT_3, border: `0.5px solid ${HAIRLINE}` }}
    >
      {copied ? "✓ Copied" : "Copy"}
    </button>
  );
};

/** Spoken answers are plain sentences, so they are shown the way they will be
 *  said — a little larger, with room to breathe — instead of going through the
 *  markdown renderer meant for code and structured answers. */
const SpokenAnswer: React.FC<{ text: string; streaming: boolean }> = ({ text, streaming }) => (
  <div
    className="px-5 py-4 flex flex-col gap-3"
    style={{ userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties}
  >
    {text
      .replace(/\*\*(.+?)\*\*/g, "$1")
      .split(/\n{2,}/)
      .map((para, i, all) => (
        <p key={i} className="text-[1.07em] leading-[1.65] max-w-[68ch]" style={{ color: TEXT }}>
          {para}
          {streaming && i === all.length - 1 && (
            <span className="inline-block w-1.5 h-4 ml-1 align-text-bottom animate-pulse" style={{ background: ACCENT }} />
          )}
        </p>
      ))}
  </div>
);

const iconButton = "w-7 h-7 flex items-center justify-center rounded-full transition-colors disabled:opacity-25 outline-none";

interface AnswerPanelProps {
  activeTab: InterviewTab;
  /** The page on screen, or null when the session has no answers yet. */
  page: AnswerPage | null;
  pageIndex: number;
  totalPages: number;
  onPrev: () => void;
  onNext: () => void;
  /** Answers that arrived after the one on screen. */
  newerCount: number;
  onNewest: () => void;
  onClearSession: () => void;
  onOpenPicker: () => void;
  /** Something that covers the panel while it is open (the answer picker). */
  overlay?: React.ReactNode;
  isLiveActive: boolean;
  /** Listening / forming question / answering / done. */
  status: "listening" | "forming" | "answering" | "done" | "ready";
  /** A job interview or a regular call (changes the speaker label). */
  mode: SessionMode;
  /** Answer text size (12 / 16 / 20 / 24 px). */
  fontSize: number;
  onFontSizeChange: (size: AnswerFontSize) => void;
  sectioned: ParsedAnswer | null;
  onVote: (vote: AnswerVote | undefined) => void;
  /** Shown when live mode is on and nothing has been asked yet. */
  statusWarning: string;
  /** The transcription engine is not ready (no Deepgram key). */
  engineMissing: boolean;
  downloadProgress: number | null;
  onOpenSettings: () => void;
  /** The chat thread, shown instead of the answer when the Chat tab is active. */
  chat: React.ReactNode;
  onClearChat: () => void;
  /** The follow-up box and the export row, under the answer. */
  footer: React.ReactNode;
  bodyRef: React.RefObject<HTMLDivElement>;
}

export const AnswerPanel: React.FC<AnswerPanelProps> = ({
  activeTab, page, pageIndex, totalPages, onPrev, onNext, newerCount, onNewest,
  onClearSession, onOpenPicker, overlay, isLiveActive, status, mode, fontSize,
  onFontSizeChange, sectioned, onVote, statusWarning, engineMissing,
  downloadProgress, onOpenSettings, chat, onClearChat, footer, bodyRef,
}) => {
  const speaker = otherSpeaker(mode);
  const statusLabel = status === "answering" ? "Answering"
    : status === "forming" ? "Forming question"
    : status === "listening" ? "Listening"
    : status === "ready" ? "Ready"
    : "Done";
  const statusColor = status === "answering" || status === "listening" ? ACCENT : status === "forming" ? "#f5a524" : TEXT_3;

  const cycleSize = () => {
    const i = ANSWER_FONT_SIZES.indexOf(fontSize as (typeof ANSWER_FONT_SIZES)[number]);
    onFontSizeChange(ANSWER_FONT_SIZES[(i + 1) % ANSWER_FONT_SIZES.length] as AnswerFontSize);
  };

  return (
    <section
      data-testid="answer-panel"
      className="relative flex-1 min-w-0 min-h-0 flex flex-col"
      style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}
    >
      {overlay}

      {/* ── Header: status, New, pager, text size, answers, clear ──
          One row at every width. The status gives way first: it shortens
          instead of pushing the controls past the edge of the panel. */}
      <div
        className="answer-header flex-none flex items-center gap-2 px-4 h-11"
        style={{ borderBottom: `0.5px solid ${HAIRLINE}` }}
      >
        {activeTab === "chat" ? (
          <>
            <span className="text-[12px] font-semibold" style={{ color: TEXT_2 }}>Chat</span>
            <div className="flex-1" />
            <button
              onClick={onClearChat}
              className="px-2 h-6 rounded-full text-[10px] font-medium transition-colors"
              style={{ color: TEXT_3, border: `0.5px solid ${HAIRLINE}` }}
            >
              Clear
            </button>
          </>
        ) : (
          <>
            <span
              data-testid="answer-status"
              className="min-w-0 truncate text-[10px] font-semibold uppercase tracking-[0.08em] whitespace-nowrap"
              style={{ color: statusColor }}
              title={statusLabel}
            >
              {statusLabel}
            </span>

            <div className="flex-1 min-w-0" />

            {/* Newer answers are waiting off-screen. The reply on screen stays
                put until the user comes for them. */}
            {newerCount > 0 && (
              <button
                data-testid="new-badge"
                onClick={onNewest}
                title="Go to the newest answer (Ctrl+N)"
                className="flex items-center gap-1.5 px-2.5 h-6 rounded-full text-[10px] font-semibold whitespace-nowrap transition-colors"
                style={{ background: ACCENT_SOFT, color: ACCENT, border: `0.5px solid ${ACCENT}` }}
              >
                <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT }} />
                {newerCount} new
              </button>
            )}

            <button
              onClick={onPrev}
              disabled={pageIndex === 0 || totalPages === 0}
              title="Previous answer (Ctrl+8)"
              aria-label="Previous answer"
              className={iconButton}
              style={{ color: TEXT_3, border: `0.5px solid ${HAIRLINE}` }}
            >‹</button>
            <span
              data-testid="pager"
              className="text-[11px] tabular-nums min-w-[44px] text-center"
              style={{ color: TEXT_3, fontFamily: "var(--font-mono)" }}
            >
              {totalPages === 0 ? "—" : `${pageIndex + 1} / ${totalPages}`}
            </span>
            <button
              onClick={onNext}
              disabled={pageIndex >= totalPages - 1 || totalPages === 0}
              title="Next answer (Ctrl+2)"
              aria-label="Next answer"
              className={iconButton}
              style={{ color: TEXT_3, border: `0.5px solid ${HAIRLINE}` }}
            >›</button>

            {/* Answer text size, changed without leaving the call. */}
            <button
              data-testid="answer-size"
              onClick={cycleSize}
              title={`Answer text size: ${fontSize} px — click to change`}
              className="px-2 h-7 rounded-full text-[10px] font-semibold tabular-nums transition-colors"
              style={{ color: TEXT_3, border: `0.5px solid ${HAIRLINE}`, fontFamily: "var(--font-mono)" }}
            >
              A{fontSize}
            </button>

            {/* Every answer of the session, with search and marks. */}
            <button
              data-testid="open-answer-picker"
              onClick={onOpenPicker}
              title="All answers — search and mark"
              className="flex items-center gap-1.5 px-2.5 h-7 rounded-full text-[10px] font-medium transition-colors"
              style={{ color: TEXT_3, border: `0.5px solid ${HAIRLINE}` }}
            >
              <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round"><line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><circle cx="3.5" cy="6" r="1"/><circle cx="3.5" cy="12" r="1"/><circle cx="3.5" cy="18" r="1"/></svg>
              {/* Only with room to spare in this panel — see .answer-header in global.css. */}
              <span className="answer-header-roomy">Answers</span>
            </button>

            <button
              onClick={onClearSession}
              title="Clear session"
              aria-label="Clear session"
              className={iconButton}
              style={{ color: TEXT_3, border: `0.5px solid ${HAIRLINE}` }}
            >
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2">
                <path d="M21.5 2v6h-6M21.34 15.57a10 10 0 1 1-.59-9.21L21.5 8" />
              </svg>
            </button>
          </>
        )}
      </div>

      {/* ── Body ── */}
      <div ref={bodyRef} className="flex-1 min-h-0 overflow-y-auto px-5 py-4">
        {activeTab === "chat" ? chat : (
          <AnimatePresence mode="wait">
            {totalPages === 0 ? (
              isLiveActive ? (
                /* Listening — nothing has been asked yet */
                <motion.div key="listening" initial={{ opacity: 0 }} animate={{ opacity: 1 }}
                  className="h-full flex flex-col items-center justify-center gap-3 py-8 text-center px-4">
                  <div className="flex items-center gap-2">
                    <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT }} />
                    <span className="text-[14px]" style={{ color: TEXT_2 }}>
                      Listening… the answer appears here when the {speaker.toLowerCase()} asks something
                    </span>
                  </div>
                  {/* Was previously silent — an active session with zero
                      audio detected for 12s now surfaces exactly why
                      instead of leaving the user staring at nothing. */}
                  {statusWarning && (
                    <div
                      className="flex items-start gap-2 px-3 py-2.5 rounded-[16px] max-w-[380px]"
                      style={{ border: "0.5px solid rgba(245,165,36,0.4)", background: "rgba(245,165,36,0.08)" }}
                    >
                      <span className="text-[13px] shrink-0">⚠️</span>
                      <p className="text-[11px] leading-relaxed text-left" style={{ color: "rgba(253,230,138,0.9)" }}>{statusWarning}</p>
                    </div>
                  )}
                </motion.div>
              ) : (
                /* Empty state */
                <motion.div key="empty" initial={{ opacity: 0 }} animate={{ opacity: 1 }}
                  className="h-full flex flex-col items-center justify-center gap-4 text-center py-8">
                  <CloakLogo size={72} variant="hello" alt="" />
                  <div>
                    <p className="text-[15px] font-semibold mb-2" style={{ color: TEXT_2 }}>CloakIQ is ready</p>
                    <p className="text-[13px] leading-relaxed" style={{ color: TEXT_3 }}>
                      Click <span style={{ color: ACCENT }} className="font-semibold">Listen</span> to start live transcription<br />
                      or <span className="font-semibold" style={{ color: TEXT_2 }}>Screen</span> to capture &amp; solve
                    </p>
                  </div>
                  {engineMissing && (
                    downloadProgress !== null ? (
                      <div
                        className="flex items-center gap-2 px-3 py-1.5 rounded-full mt-2"
                        style={{ border: "0.5px solid rgba(96,165,250,0.4)", background: "rgba(96,165,250,0.08)" }}
                      >
                        <span className="w-1.5 h-1.5 bg-blue-400 rounded-full animate-pulse" />
                        <span className="text-[10px] text-blue-300">{`Loading engine... ${downloadProgress}%`}</span>
                      </div>
                    ) : (
                      <button
                        onClick={onOpenSettings}
                        className="flex items-center gap-2 px-3 py-1.5 rounded-full mt-2 transition-colors"
                        style={{ border: "0.5px solid rgba(245,165,36,0.4)", background: "rgba(245,165,36,0.08)" }}
                      >
                        <span className="w-1.5 h-1.5 rounded-full" style={{ background: "#f5a524" }} />
                        <span className="text-[10px]" style={{ color: "rgba(253,230,138,0.95)" }}>Deepgram API key missing — open Settings</span>
                      </button>
                    )
                  )}
                </motion.div>
              )
            ) : (
              <motion.div key={page?.id ?? "none"}
                initial={{ opacity: 0, x: 6 }} animate={{ opacity: 1, x: 0 }}
                exit={{ opacity: 0, x: -6 }} transition={{ duration: 0.1 }}
                className="flex flex-col gap-5">

                {/* ── The question, quoted ── hidden for screen analysis,
                    which has no spoken question to show. */}
                {page?.question && (
                  <div>
                    <div className="flex items-center justify-between mb-2">
                      <div className="flex items-center gap-1.5">
                        <span data-testid="question-speaker" className="text-[10px] font-semibold uppercase tracking-[0.08em]" style={{ color: TEXT_3 }}>{speaker}</span>
                        <span className="text-[9px]" style={{ color: TEXT_3, fontFamily: "var(--font-mono)" }}>Q{pageIndex + 1}</span>
                        {page?.pending && (
                          <span
                            data-testid="forming-label"
                            className="flex items-center gap-1 px-1.5 py-0.5 rounded-full text-[8.5px] font-semibold uppercase tracking-wider"
                            style={{ background: "rgba(245,165,36,0.1)", color: "rgba(253,230,138,0.95)", border: "0.5px solid rgba(245,165,36,0.35)" }}
                          >
                            <span className="w-1 h-1 rounded-full animate-pulse" style={{ background: "#f5a524" }} /> Forming question
                          </span>
                        )}
                      </div>
                      <CopyButton text={page.question} />
                    </div>
                    <div
                      className="text-[14px] leading-relaxed rounded-[16px] px-4 py-3"
                      style={{ color: TEXT, background: SURFACE_2, borderLeft: `2px solid ${ACCENT}` }}
                    >
                      {page.question}
                    </div>
                  </div>
                )}

                {/* ── The answer ── */}
                <div>
                  <div className="flex items-center justify-between mb-2">
                    <div className="flex items-center gap-1.5">
                      <span className="text-[10px] font-semibold uppercase tracking-[0.08em]" style={{ color: ACCENT }}>CloakIQ Answer</span>
                      {page?.streaming && (
                        <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT }} />
                      )}
                    </div>
                    {!page?.streaming && !!page?.answer && <CopyButton text={page.answer} />}
                  </div>
                  <div
                    className="answer-text rounded-[16px] overflow-hidden"
                    style={{ background: SURFACE_2, border: `0.5px solid ${HAIRLINE}`, fontSize: `${fontSize}px` }}
                  >
                    {page?.answer ? (
                      /* Key steps / Code / Explanation render as
                         collapsible sections; everything else as before. */
                      sectioned ? (
                        <AnswerSections parsed={sectioned} isStreaming={!!page.streaming} />
                      ) : page.kind !== "screen" && !page.answer.includes("```") ? (
                        <SpokenAnswer text={page.answer} streaming={!!page.streaming} />
                      ) : (
                        <SolutionCard
                          content={page.answer}
                          isStreaming={!!page.streaming}
                        />
                      )
                    ) : page?.pending ? (
                      /* The question is still being formed */
                      <div className="flex items-center gap-2 px-5 py-4 text-[13px]" style={{ color: "rgba(253,230,138,0.8)" }}>
                        <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: "#f5a524" }} />
                        Forming question…
                      </div>
                    ) : (
                      /* First token has not arrived yet */
                      <div className="flex items-center gap-2 px-5 py-4">
                        <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT }} />
                        <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT, animationDelay: "0.2s" }} />
                        <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT, animationDelay: "0.4s" }} />
                      </div>
                    )}
                  </div>
                  {page && !page.streaming && !!page.answer && (
                    <div className="mt-2 flex items-center justify-between gap-2">
                      {/* How long this answer took to start; red when
                          another provider had to answer. */}
                      <p
                        data-testid="answer-footer"
                        className={`text-[10px] truncate ${page.latency?.fallback ? "text-red-400" : ""}`}
                        style={page.latency?.fallback ? undefined : { color: TEXT_3, fontFamily: "var(--font-mono)" }}
                        title={page.latency ? `${page.latency.model} · ${page.latency.reason}` : undefined}
                      >
                        {latencyFooter(page.latency)}
                      </p>
                      {/* The user's verdict on this answer. */}
                      <div className="flex items-center gap-1 shrink-0">
                        <button
                          data-testid="vote-up"
                          aria-pressed={page.vote === "up"}
                          title="Helpful"
                          onClick={() => onVote(page.vote === "up" ? undefined : "up")}
                          className="w-7 h-7 rounded-full text-[11px] leading-none transition-colors"
                          style={page.vote === "up"
                            ? { background: ACCENT, color: ON_ACCENT, border: `0.5px solid ${ACCENT}` }
                            : { color: TEXT_3, border: `0.5px solid ${HAIRLINE}` }}
                        >👍</button>
                        <button
                          data-testid="vote-down"
                          aria-pressed={page.vote === "down"}
                          title="Not helpful"
                          onClick={() => onVote(page.vote === "down" ? undefined : "down")}
                          className="w-7 h-7 rounded-full text-[11px] leading-none transition-colors"
                          style={page.vote === "down"
                            ? { background: "rgba(239,68,68,0.16)", color: RED, border: `0.5px solid ${RED}` }
                            : { color: TEXT_3, border: `0.5px solid ${HAIRLINE}` }}
                        >👎</button>
                      </div>
                    </div>
                  )}
                </div>
              </motion.div>
            )}
          </AnimatePresence>
        )}
      </div>

      {footer}
    </section>
  );
};
