import React from "react";
import { ACCENT, HAIRLINE, ON_ACCENT, RED, RED_BORDER, RED_SOFT, TEXT_2, TEXT_3 } from "../lib/theme";
import { LANGUAGES, languageName, languageShort } from "../lib/languages";
import { otherSpeaker, type SessionMode } from "../lib/mode";

export type LiveState = "listening" | "forming" | "answering";
export type InterviewTab = "ai" | "screen" | "chat";

interface BottomBarProps {
  isLiveActive: boolean;
  onToggleLive: () => void;
  onScreenAnalysis: () => void;
  activeTab: InterviewTab;
  onTabChange: (tab: InterviewTab) => void;
  /** Ends the call and saves it. */
  onStop: () => void;
  onOpenSettings: () => void;
  /** Collapse the whole overlay to just the logo. */
  onMinimize: () => void;
  /** Listening / forming question / answering / reconnecting. */
  liveState: LiveState;
  reconnecting?: boolean;
  /** Seconds since the interview screen opened. */
  timer: number;
  autoAI: boolean;
  onToggleAutoAI: () => void;
  /** Window opacity (0.2 – 1). */
  opacity: number;
  onOpacityChange: (value: number) => void;
  /** The transcription language (a Deepgram code; blank = English). */
  language: string;
  onLanguageChange: (code: string) => void;
  /** A job interview or a regular call (changes the speaker label). */
  mode: SessionMode;
  /** The transcript panel: shown or not, and whether the window is wide enough to show it. */
  transcriptVisible: boolean;
  transcriptAvailable: boolean;
  onToggleTranscript: () => void;
}

const Icon = {
  mic: (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z" />
      <path d="M19 10v2a7 7 0 0 1-14 0v-2" />
      <line x1="12" y1="19" x2="12" y2="22" />
    </svg>
  ),
  answer: (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9z" />
      <path d="M19 16l.7 1.8L21.5 18.5l-1.8.7L19 21l-.7-1.8-1.8-.7 1.8-.7z" />
    </svg>
  ),
  screen: (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <rect x="2" y="3" width="20" height="14" rx="2" />
      <path d="M8 21h8M12 17v4" />
    </svg>
  ),
  chat: (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
    </svg>
  ),
  more: (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <circle cx="5" cy="12" r="1.4" /><circle cx="12" cy="12" r="1.4" /><circle cx="19" cy="12" r="1.4" />
    </svg>
  ),
  hide: (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M5 12h14M13 6l6 6-6 6" />
    </svg>
  ),
  transcript: (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <path d="M4 6h16M4 12h16M4 18h10" />
    </svg>
  ),
};

const fmt = (s: number) => `${Math.floor(s / 60)}:${(s % 60).toString().padStart(2, "0")}`;

/** A pill button: 24 px radius, hairline border, no shadow. */
const pill = "h-8 px-3 rounded-full text-[12px] font-medium whitespace-nowrap flex items-center gap-1.5 transition-colors outline-none shrink-0";
const quiet = { background: "transparent", color: TEXT_3, border: `0.5px solid ${HAIRLINE}` } as const;
const on = { background: "rgba(255,255,255,0.10)", color: "rgba(255,255,255,0.95)", border: "0.5px solid transparent" } as const;

// The bar has to fit every window from 400 px wide upwards without losing a
// control, so what it shows grows with the width. Every control is always
// there — only words are dropped; each width below is the narrowest window in
// which that much fits on one row with the longest language label, a
// ten-minute timer and the longest state word (measured from the bundled font,
// with a margin for borders that round up to a whole pixel):
//
//   400 px  Listen · Auto · Answer · Screen · Chat · state dot · timer · language · hide · more · End
//   580 px  + the transcript toggle
//   710 px  + the opacity slider (it is in Settings as well)
//   830 px  + the words Answer / Screen / Chat / More
//   990 px  + the word for the live state
//
// Below about 590 px even the shortest set is wider than the window. The two
// groups then wrap onto two rows as whole groups — they are single flex items —
// so nothing is ever pushed past the edge of the card and cut off.

export const BottomBar: React.FC<BottomBarProps> = ({
  isLiveActive, onToggleLive, onScreenAnalysis, activeTab, onTabChange, onStop,
  onOpenSettings, onMinimize, liveState, reconnecting = false, timer,
  autoAI, onToggleAutoAI, opacity, onOpacityChange, language, onLanguageChange,
  mode, transcriptVisible, transcriptAvailable, onToggleTranscript,
}) => {
  const [langOpen, setLangOpen] = React.useState(false);
  const langRef = React.useRef<HTMLDivElement>(null);
  const langListRef = React.useRef<HTMLDivElement>(null);

  // The language list closes on a click anywhere outside it. A custom
  // list rather than a native <select>: a native dropdown is its own window,
  // which the capture exclusion does not cover.
  React.useEffect(() => {
    if (!langOpen) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (!langRef.current?.contains(target) && !langListRef.current?.contains(target)) setLangOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [langOpen]);

  const stateLabel = reconnecting
    ? "Reconnecting…"
    : liveState === "answering"
      ? "Answering"
      : liveState === "forming"
        ? "Forming question"
        : "Listening";
  const stateDot = reconnecting || liveState === "forming" ? "#f5a524" : ACCENT;

  return (
    <div
      data-testid="bottom-bar"
      className="relative flex-none flex flex-wrap items-center gap-x-1.5 gap-y-1 pl-3 pr-5 py-1.5 min-h-12"
      style={{ borderTop: `0.5px solid ${HAIRLINE}`, WebkitAppRegion: "no-drag" } as React.CSSProperties}
    >
      {/* ── Audio controls and the three views ── one group. */}
      <div className="flex items-center gap-1.5">
        <button
          data-testid="bottom-listen"
          onClick={onToggleLive}
          title={isLiveActive ? "Stop listening" : `Listen to the ${otherSpeaker(mode).toLowerCase()}`}
          className={`${pill} font-semibold`}
          style={isLiveActive ? { background: ACCENT, color: ON_ACCENT, border: "0.5px solid transparent" } : quiet}
        >
          {isLiveActive ? <span className="w-2 h-2 rounded-[2px]" style={{ background: ON_ACCENT }} /> : Icon.mic}
          {isLiveActive ? "Stop" : "Listen"}
        </button>

        <button
          data-testid="bottom-auto"
          onClick={onToggleAutoAI}
          title={autoAI ? "Auto answers are on" : "Auto answers are off"}
          aria-pressed={autoAI}
          className={pill}
          style={autoAI ? { background: ACCENT, color: ON_ACCENT, border: "0.5px solid transparent" } : quiet}
        >
          Auto
        </button>

        <div className="w-px h-4 mx-0.5 shrink-0" style={{ background: HAIRLINE }} />

        <button
          data-testid="bottom-answer"
          onClick={() => onTabChange("ai")}
          title="Answer"
          className={pill}
          style={activeTab === "ai" ? on : quiet}
        >
          {Icon.answer}
          <span className="hidden min-[830px]:inline">Answer</span>
        </button>
        <button
          data-testid="bottom-screen"
          onClick={onScreenAnalysis}
          title="Screen — capture and solve what is on screen"
          className={pill}
          style={activeTab === "screen" ? on : quiet}
        >
          {Icon.screen}
          <span className="hidden min-[830px]:inline">Screen</span>
        </button>
        <button
          data-testid="bottom-chat"
          onClick={() => onTabChange("chat")}
          title="Chat"
          className={pill}
          style={activeTab === "chat" ? on : quiet}
        >
          {Icon.chat}
          <span className="hidden min-[830px]:inline">Chat</span>
        </button>
        {transcriptAvailable && (
          <button
            data-testid="bottom-transcript"
            onClick={onToggleTranscript}
            title={transcriptVisible ? "Hide the transcript" : "Show the transcript"}
            aria-pressed={transcriptVisible}
            className={`${pill} px-2`}
            style={transcriptVisible ? on : quiet}
          >
            {Icon.transcript}
          </button>
        )}
      </div>

      {/* ── Drag region ── the window is frameless, so this empty space is
          where the overlay can be moved from. */}
      <div className="flex-1 min-w-[8px] self-stretch" style={{ WebkitAppRegion: "drag" } as React.CSSProperties} />

      {/* ── The call and the window ── the second group; it moves to a second
          row, as a whole, when the window is too narrow for one. */}
      <div className="flex items-center gap-1.5 ml-auto">
        {/* Live state chip: listening / forming question / answering. The word
            needs a wide window; the pulsing dot is always there. */}
        {isLiveActive && (
          <div className="flex items-center gap-1.5 shrink-0" data-testid="live-state-chip" title={stateLabel}>
            <span className="relative flex h-2 w-2">
              <span className="animate-ping absolute inset-0 rounded-full opacity-50" style={{ background: stateDot }} />
              <span className="relative rounded-full h-2 w-2" style={{ background: stateDot }} />
            </span>
            <span className="hidden min-[990px]:inline text-[10px] font-semibold uppercase tracking-[0.08em] whitespace-nowrap" style={{ color: stateDot }}>
              {stateLabel}
            </span>
          </div>
        )}

        <span
          className="text-[11px] tabular-nums shrink-0"
          style={{ color: isLiveActive ? ACCENT : TEXT_3, fontFamily: "var(--font-mono)" }}
        >
          {fmt(timer)}
        </span>

        {/* Language */}
        <div ref={langRef} className="relative shrink-0">
          <button
            data-testid="live-language"
            aria-expanded={langOpen}
            onClick={() => setLangOpen((o) => !o)}
            title={`Language: ${languageName(language)}`}
            className={`${pill} px-2.5`}
            style={quiet}
          >
            {/* A custom code can be any length; the full name is in the tooltip. */}
            <span className="max-w-[40px] truncate">{languageShort(language)}</span>
          </button>
        </div>

        {/* Window opacity */}
        <input
          data-testid="live-opacity"
          type="range" min="20" max="100"
          value={Math.round(opacity * 100)}
          onChange={(e) => onOpacityChange(parseInt(e.target.value) / 100)}
          title="Window opacity"
          className="hidden min-[710px]:block w-14 h-1 cursor-pointer shrink-0"
          style={{ accentColor: ACCENT }}
        />

        <button
          data-testid="bottom-hide"
          onClick={onMinimize}
          title="Hide — collapse to the logo"
          aria-label="Minimize CloakIQ"
          className={`${pill} px-2`}
          style={quiet}
        >
          {Icon.hide}
        </button>
        <button
          data-testid="bottom-more"
          onClick={onOpenSettings}
          title="Settings"
          className={pill}
          style={quiet}
        >
          {Icon.more}
          <span className="hidden min-[830px]:inline">More</span>
        </button>
        <button
          data-testid="bottom-end"
          onClick={onStop}
          title="End the call and save it"
          className={`${pill} font-semibold`}
          style={{ background: RED_SOFT, color: RED, border: `0.5px solid ${RED_BORDER}` }}
        >
          End
        </button>
      </div>

      {/* The language list opens above the bar, whichever row its button is
          on, and is never taller than the space above the bar. */}
      {langOpen && (
        <div
          ref={langListRef}
          data-testid="live-language-list"
          className="absolute right-3 bottom-full mb-2 z-40 w-48 max-h-[min(224px,calc(100vh-140px))] overflow-y-auto rounded-[16px] p-1"
          style={{ background: "#18181b", border: `0.5px solid ${HAIRLINE}`, scrollbarWidth: "thin" } as React.CSSProperties}
        >
          {LANGUAGES.map((l) => (
            <button
              key={l.code}
              data-testid="live-language-option"
              onClick={() => { onLanguageChange(l.code); setLangOpen(false); }}
              className="w-full text-left px-2 py-1 rounded-[10px] text-[11px] flex items-center justify-between gap-2 text-white/60 hover:bg-white/[0.06]"
              style={l.code === language ? { background: "rgba(255,255,255,0.08)", color: "rgba(255,255,255,0.95)" } : undefined}
            >
              <span className="truncate">{l.name}</span>
              <span className="text-[9px] text-white/30 shrink-0" style={{ fontFamily: "var(--font-mono)" }}>{l.code}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
};
