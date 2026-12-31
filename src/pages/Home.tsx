import React, { useEffect, useState, useCallback, useRef } from "react";
import { motion, AnimatePresence } from "framer-motion";
import { useStore } from "../store/useStore";
import { streamWithFallback, streamWithHedge, warmProviderConnection, describeFailure, type AttemptInfo, type FallbackEvent, type ProviderName } from "../lib/ai";
import { detectQuestion, type QuestionContext } from "../lib/questionDetector";
import { appendDetectorLog, markManualSend } from "../lib/detectorLog";
import { parseAnswerSections } from "../lib/answerSections";
import { AnswerSections } from "../components/AnswerSections";
import { finalizeLatency, latencyFooter, recordLatency } from "../lib/latency";
import { canAutoJump } from "../lib/autoJump";
import type { AnswerVote, LatencyRecord, QAPair } from "../store/useStore";
import { copyTranscript, saveTranscript } from "../lib/export";
import { AnswerPicker } from "../components/AnswerPicker";
import { canMark, type PickerItem } from "../lib/answerPicker";
import { useNotesActions } from "../hooks/useNotes";
import { patchHistoryEntry } from "../lib/history";
import { ATTACHMENT_MAX_FILES, firstAttachmentImage, formatBytes, readAttachment, buildAttachmentPrompt, type Attachment } from "../lib/attachments";
import { ACCEPT_ATTR } from "../lib/resume/types";
import { otherSpeaker, sessionMode } from "../lib/mode";
import type { TranscriptSegment } from "../store/useStore";
import { activeProviderKey, isProviderDisabled, usableApiKeys } from "../lib/providerState";
import { buildPrompt, buildLiveInterviewPrompt, buildChatPrompt, buildFollowUpPrompt } from "../lib/prompts";
import { v4 as uuidv4 } from "uuid";
import { BottomBar } from "../components/BottomBar";
import { TranscriptPanel } from "../components/TranscriptPanel";
import { AnswerPanel, type AnswerPage as QaPage, type InterviewTab } from "../components/AnswerPanel";
import { HomeSettingsPanel } from "../components/HomeSettingsPanel";
import { MinimizedLogo } from "../components/MinimizedLogo";
import { SolutionCard } from "../components/SolutionCard";
import { useInterviewAudio } from "../hooks/useInterviewAudio";
import { compressScreenshot } from "../lib/utils/imageCompressor";
import { CloakLogo } from "../components/CloakLogo";
import { ACCENT, HAIRLINE, ON_ACCENT, RED, RED_BORDER, SURFACE_2, SURFACE_3, TEXT, TEXT_2, TEXT_3, WINDOW_BG } from "../lib/theme";

/** A drag strip that resizes the overlay window. The window is frameless, so
 *  without these there is nothing to grab. `dir` is the edge: "e" right, "s"
 *  bottom, "se" the corner. */
const ResizeHandle: React.FC<{
  dir: "e" | "s" | "se";
  onSize: (size: { width: number; height: number } | null) => void;
}> = ({ dir, onSize }) => {
  const drag = useRef<{ x: number; y: number; w: number; h: number } | null>(null);
  const frame = useRef<number | null>(null);

  const end = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    drag.current = null;
    if (frame.current) { cancelAnimationFrame(frame.current); frame.current = null; }
    try { e.currentTarget.releasePointerCapture(e.pointerId); } catch { /* already released */ }
    onSize(null);
    // A drag usually ends with the pointer past the window edge. The window
    // keeps the mouse for as long as a button is held, and hands it back to
    // whatever is underneath once the pointer is released out there.
  };

  return (
    <div
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.stopPropagation();
        // Capture keeps the drag alive when the pointer outruns the window edge.
        e.currentTarget.setPointerCapture(e.pointerId);
        // The window's top-left corner stays put while it resizes, so pointer
        // movement inside the page maps 1:1 to the size change.
        drag.current = { x: e.clientX, y: e.clientY, w: window.innerWidth, h: window.innerHeight };
      }}
      onPointerMove={(e) => {
        const d = drag.current;
        if (!d) return;
        const width = dir !== "s" ? d.w + (e.clientX - d.x) : d.w;
        const height = dir !== "e" ? d.h + (e.clientY - d.y) : d.h;
        if (frame.current) cancelAnimationFrame(frame.current);
        frame.current = requestAnimationFrame(() => {
          frame.current = null;
          window.cloakiq.setSize(width, height);
          onSize({ width: Math.round(width), height: Math.round(height) });
        });
      }}
      onPointerUp={end}
      onPointerCancel={end}
      className={
        dir === "e" ? "absolute top-3 bottom-3 right-0 w-2 cursor-ew-resize" :
        dir === "s" ? "absolute left-3 right-3 bottom-0 h-2 cursor-ns-resize" :
        "absolute right-0 bottom-0 w-5 h-5 cursor-nwse-resize flex items-end justify-end p-1 group"
      }
      style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}
    >
      {dir === "se" && (
        <svg width="9" height="9" viewBox="0 0 9 9" className="text-white/20 group-hover:text-white/60 transition-colors" aria-hidden="true">
          <path d="M8 1L1 8M8 4.5L4.5 8" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" fill="none" />
        </svg>
      )}
    </div>
  );
};

export const Home: React.FC = () => {
  const {
    isStreaming, error, settings, sessionMessages,
    autoStartLive, audioReady, endCallRequested,
    setIsStreaming, setError, resetSession, addToHistory, addSessionMessage, updateSettings, interviewSession,
  } = useStore();

  const [settingsOpen, setSettingsOpen] = useState(false);
  // Minimized = the whole overlay collapsed to just the logo. Everything stays mounted
  // (live audio, streaming answers and the session keep running); it is only hidden.
  const [collapsed, setCollapsed] = useState(false);
  const [fullyHidden, setFullyHidden] = useState(false);
  const handleMinimize = useCallback(() => setCollapsed(true), []);
  const handleExpand = useCallback(() => {
    setFullyHidden(false);
    setCollapsed(false);
  }, []);
  const [followUpText, setFollowUpText] = useState("");
  const [activeTab, setActiveTab] = useState<InterviewTab>("ai");
  const [liveActive, setLiveActive] = useState(false);
  // Fix: load autoAI from saved settings instead of hardcoded true
  const [autoAI, setAutoAI] = useState(() => settings.autoAI ?? true);

  // ── Answers ────────────────────────────────────────────────────────────────
  // `pages` holds every answer of the session, oldest first; `pageIndex` is the
  // one on screen. A new page only takes over the view when the user asked for
  // it (Send, screenshot, follow-up, Ctrl+N) — answers picked up automatically
  // from the live transcript wait their turn behind the one being read.
  const [pages, setPages] = useState<QaPage[]>([]);
  const [pageIndex, setPageIndex] = useState(0);
  const jumpToIdRef = useRef<string | null>(null);
  // The view may only move to a new automatic answer when the user is on
  // the newest page and has not touched anything for two seconds.
  const lastInteractionRef = useRef<number>(Date.now());
  const pagesLenRef = useRef(0);
  const pageIndexRef = useRef(0);
  const settingsOpenRef = useRef(false);
  useEffect(() => {
    const mark = () => { lastInteractionRef.current = Date.now(); };
    const opts = { capture: true, passive: true };
    window.addEventListener("wheel", mark, opts);
    window.addEventListener("keydown", mark, opts);
    window.addEventListener("pointerdown", mark, opts);
    window.addEventListener("touchstart", mark, opts);
    // Scroll events do not bubble, but they do travel down the capture phase,
    // so this one listener covers the answer body and the settings panel.
    window.addEventListener("scroll", mark, opts);
    return () => {
      window.removeEventListener("wheel", mark, opts);
      window.removeEventListener("keydown", mark, opts);
      window.removeEventListener("pointerdown", mark, opts);
      window.removeEventListener("touchstart", mark, opts);
      window.removeEventListener("scroll", mark, opts);
    };
  }, []);
  const [resizeSize, setResizeSize] = useState<{ width: number; height: number } | null>(null);

  // Shown briefly whenever streamWithFallback actually switches provider —
  // this is the whole point of making the switch visible instead of silent.
  const [fallbackNotice, setFallbackNotice] = useState<string | null>(null);
  useEffect(() => {
    if (!fallbackNotice) return;
    const t = setTimeout(() => setFallbackNotice(null), 6000);
    return () => clearTimeout(t);
  }, [fallbackNotice]);

  // ── Session tracking ────────────────────────────────────────────────────────
  const sessionStartRef   = useRef<number>(Date.now());
  const featuresUsedRef   = useRef<Set<"ai-answer" | "screen" | "chat">>(new Set());
  const sessionQARef      = useRef<QAPair[]>([]);
  // Chat state
  const [chatMessages, setChatMessages] = useState<{ role: "user" | "assistant"; text: string; files?: string[] }[]>([]);
  const [chatInput, setChatInput] = useState("");
  const [chatStreaming, setChatStreaming] = useState(false);

  const audio = useInterviewAudio();

  // Screenshots taken by the global Ctrl+E shortcut that have not been sent to
  // the AI yet. The main process fires "screenshot" and then "solve" 100 ms
  // later, so the solve handler waits for the compression job before reading this.
  const pendingShotsRef = useRef<string[]>([]);
  const pendingShotJobRef = useRef<Promise<void> | null>(null);
  const abortControllerRef = useRef<AbortController | null>(null);
  const bodyRef = useRef<HTMLDivElement>(null);

  useEffect(() => () => { abortControllerRef.current?.abort(); }, []);

  // Auto scroll chat. The answer body is the scroll container, so it is moved
  // directly: scrollIntoView also scrolls whatever encloses it, which can shift
  // the whole overlay when the window is small.
  useEffect(() => {
    if (activeTab !== "chat") return;
    const body = bodyRef.current;
    body?.scrollTo({ top: body.scrollHeight, behavior: "smooth" });
  }, [chatMessages, chatStreaming, activeTab]);

  // Keep the connection to every configured provider warm for the whole
  // interview, so neither the first answer nor the first answer after a
  // fallback spends its first ~0.2s+ on DNS/TCP/TLS. Idle connections get
  // dropped after a few minutes, hence the periodic refresh. This only runs on
  // the interview screen (the user started a session), never at app start.
  const warmTargets = Object.keys(usableApiKeys(settings)).join(",");
  useEffect(() => {
    const names = warmTargets ? (warmTargets.split(",") as ProviderName[]) : [];
    names.forEach(warmProviderConnection);
    const t = window.setInterval(() => names.forEach(warmProviderConnection), 4 * 60 * 1000);
    return () => window.clearInterval(t);
  }, [warmTargets]);

  // ── Core AI Stream ──────────────────────────────────────────────────────────
  // One request writes into one page. The page already exists when the first
  // token arrives, so nothing on screen has to be cleared or replaced to show a
  // new answer, and an answer that arrives while the user is reading another one
  // simply fills in off-screen.
  const runAnswer = useCallback(async (page: {
    id: string;
    kind: QaPage["kind"];
    question: string;
    prompt: string;
    screenshot?: string;
    maxTokens: number;
    /** When the question was detected. */
    detectedAt: number;
    /** The user asked for this answer (Send, screenshot, follow-up) rather than it being picked up automatically. */
    explicit: boolean;
  }) => {
    const providerName = settings.activeProvider;
    const activeKey = activeProviderKey(settings);

    // A page that never got an answer (no key, error, interrupted) is not worth keeping.
    const dropEmpty = () =>
      setPages(prev => prev.flatMap(p => (p.id === page.id ? (p.answer ? [{ ...p, streaming: false }] : []) : p)));

    if (!activeKey) {
      setError(
        isProviderDisabled(settings, providerName)
          ? `${providerName} is deactivated. Open Settings → API Keys and activate a provider.`
          : `No API key for ${providerName}. Open Settings to add one.`
      );
      dropEmpty();
      return;
    }

    // Only one answer is generated at a time: a newer request takes over from
    // the previous one, which keeps whatever it had already streamed.
    abortControllerRef.current?.abort();
    const ctrl = new AbortController();
    abortControllerRef.current = ctrl;
    const signal = ctrl.signal;

    setError(null);
    setIsStreaming(true);

    // ── What actually happened, and how long each step took ──────────────────
    const requestAt = Date.now();
    let firstTokenAt: number | null = null;
    let attempt: AttemptInfo = { provider: providerName as ProviderName, model: settings.activeModel, attempt: 0 };
    let answeredBy: AttemptInfo | null = null;
    let fallbackReason = "";
    let hedged = false;
    const onFallback = (event: FallbackEvent) => {
      fallbackReason = event.reason;
      // The provider that is about to answer has its connection opened
      // before its request goes out.
      warmProviderConnection(event.to);
      setFallbackNotice(
        event.reason === "vision"
          ? `👁️ ${event.from} can't see screenshots — this answer used ${event.to} instead.`
          : `⚠️ ${describeFailure(event)} — this answer used ${event.to} instead.`,
      );
    };
    const makeRecord = (doneAt: number | null, reason: string): LatencyRecord => {
      const who = answeredBy ?? attempt;
      return finalizeLatency({
        id: page.id,
        kind: page.kind,
        detectedAt: page.detectedAt,
        requestAt,
        firstTokenAt,
        doneAt,
        provider: who.provider,
        model: who.model,
        fallback: who.attempt > 0,
        reason,
        hedged,
      });
    };

    try {
      const historyContext = sessionMessages.slice(-4).map((m) => ({ role: m.role, content: m.content }));

      const requestOptions = {
        base64Image: page.screenshot,
        prompt: page.prompt,
        messages: historyContext,
        model: settings.activeModel,
        apiKey: activeKey,
        mimeType: page.screenshot?.includes("image/jpeg") ? "image/jpeg" : "image/png",
        maxTokens: page.maxTokens,
        // Previously this AbortController only got checked between chunks
        // inside the loop below (`if (signal.aborted) break`) — it never
        // actually reached the network call, so a request that simply never
        // received a response (not aborted, just stalled) would hang the
        // await forever. Composed with a 60s hard timeout — generous enough
        // that a normal (even slow) streaming answer won't hit it — so a
        // genuinely stalled connection eventually fails instead of hanging.
        signal: AbortSignal.any([signal, AbortSignal.timeout(60000)]),
        // Lets the fallback chain tell "the user stopped this" (never retried
        // elsewhere) from "the 60s timeout fired" (retried).
        userSignal: signal,
        // Live answers and follow-ups skip the model's hidden reasoning;
        // Screen Analysis keeps medium effort because depth matters there.
        reasoningEffort: page.kind === "screen" ? ("medium" as const) : ("low" as const),
      };

      // Hedge slow live and screen answers; chat and follow-ups never do.
      const hedge = (page.kind === "live" || page.kind === "screen") && (settings.hedgeAnswers ?? true);
      const stream = hedge
        ? streamWithHedge(
            providerName as ProviderName,
            requestOptions,
            usableApiKeys(settings),
            settings.autoSwitchProvider ?? true,
            {
              onFallback,
              modelSpeed: settings.modelSpeed,
              modelSpeedAt: settings.modelSpeedAt,
              onAttempt: (info) => { attempt = info; },
              onHedge: () => { hedged = true; },
              onWinner: (info) => { answeredBy = info; },
            },
          )
        : streamWithFallback(
            providerName as ProviderName,
            requestOptions,
            usableApiKeys(settings),
            settings.autoSwitchProvider ?? true,
            onFallback,
            settings.modelSpeed,
            (info) => { attempt = info; },
            settings.modelSpeedAt,
          );

      let full = "";
      let pending = "";
      let flushTimer: ReturnType<typeof setTimeout> | null = null;

      // Screen updates are throttled to ~20 fps so a fast stream (Groq does
      // ~500 tokens/s) does not re-render the overlay on every token. The flush
      // runs on a timer rather than on the next token, so a model that pauses
      // mid-answer still shows what it has already written.
      const flush = () => {
        if (flushTimer) { clearTimeout(flushTimer); flushTimer = null; }
        if (!pending) return;
        const add = pending;
        pending = "";
        setPages(prev => prev.map(p => (p.id === page.id ? { ...p, answer: p.answer + add } : p)));
      };

      for await (const chunk of stream) {
        if (signal.aborted) break;
        if (firstTokenAt === null) {
          firstTokenAt = Date.now();
          // An answer the user asked for is shown at once. An automatic
          // one takes the view only when the user is on the newest page and
          // has not interacted for two seconds; otherwise it waits behind the
          // "N new" badge.
          const onNewest = !settingsOpenRef.current && pagesLenRef.current - 1 - pageIndexRef.current <= 1;
          if (page.explicit || canAutoJump({ enabled: settings.autoJumpAnswers ?? true, onNewest, idleMs: Date.now() - lastInteractionRef.current })) {
            jumpToIdRef.current = page.id;
          }
        }
        full += chunk;
        pending += chunk;
        if (!flushTimer) flushTimer = setTimeout(flush, 50);
      }
      flush();

      if (signal.aborted) { dropEmpty(); return; }

      const doneAt = Date.now();
      const record = makeRecord(doneAt, fallbackReason || (hedged ? "hedge" : "ok"));
      recordLatency(record);
      setPages(prev => prev.map(p => (p.id === page.id ? { ...p, streaming: false, latency: record } : p)));

      // Track feature used
      if (page.kind === "live") featuresUsedRef.current.add("ai-answer");
      else if (page.kind === "screen") featuresUsedRef.current.add("screen");

      // Save Q&A to session history
      const questionText = page.question || "Screen Analysis";
      sessionQARef.current.push({ id: page.id, question: questionText, answer: full, feature: page.kind === "live" ? "ai-answer" : page.kind, timestamp: Date.now(), latency: record });
      addSessionMessage({ id: uuidv4(), role: "user", content: questionText, screenshotBase64: page.screenshot });
      addSessionMessage({ id: uuidv4(), role: "assistant", content: full });
    } catch (err) {
      if (signal.aborted) { dropEmpty(); return; }
      recordLatency(makeRecord(Date.now(), "failed"));
      setError(err instanceof Error ? err.message : "AI streaming failed");
      dropEmpty();
    } finally {
      if (!signal.aborted) { setIsStreaming(false); }
    }
  }, [settings, sessionMessages, setError, setIsStreaming, addSessionMessage, setFallbackNotice]);

  // Adds a page for `question` and starts generating its answer.
  // `jump` decides whether the view moves to it: true for anything the user
  // asked for, false for questions picked up automatically from the transcript.
  const addPage = useCallback((
    kind: QaPage["kind"],
    question: string,
    prompt: string,
    opts?: { screenshot?: string; maxTokens?: number; jump?: boolean; detectedAt?: number; reuseId?: string },
  ) => {
    // A question that was already shown as "forming" keeps its page; the
    // answer fills in on the page the user is already looking at.
    const id = opts?.reuseId ?? uuidv4();
    if (opts?.jump) jumpToIdRef.current = id;
    setPages(prev => {
      const page: QaPage = { id, question, answer: "", streaming: true, kind };
      return opts?.reuseId && prev.some((p) => p.id === id)
        ? prev.map((p) => (p.id === id ? page : p))
        : [...prev, page];
    });
    void runAnswer({
      id, kind, question, prompt,
      screenshot: opts?.screenshot,
      maxTokens: opts?.maxTokens ?? 800,
      detectedAt: opts?.detectedAt ?? Date.now(),
      explicit: !!opts?.jump,
    });
  }, [runAnswer]);

  // Answer something the interviewer said. 600 tokens is far more than a spoken
  // answer needs and stops a runaway response from streaming forever.
  // `detectedAt` is when the question was detected (the engine's end-of-speech
  // or the last transcript change) so the latency log can show the real wait.
  const askLive = useCallback((question: string, jump: boolean, detectedAt?: number, reuseId?: string) => {
    addPage("live", question, buildLiveInterviewPrompt(question, interviewSession), { maxTokens: 600, jump, detectedAt, reuseId });
  }, [addPage, interviewSession]);

  // ── Auto AI: answer once the interviewer stops speaking ─────────────────────
  // Two triggers, both gated by the question detector:
  //   • the engine's own end-of-speech (UtteranceEnd / speech_final), plus a
  //     400 ms grace period — new words during the grace cancel it;
  //   • a 3-second idle timer, re-armed on every transcript change, for when
  //     the engine sends no end-of-speech at all.
  const graceTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const idleTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const endPendingRef = useRef(false);
  const lastEndRef = useRef(0);
  const lastStartedRef = useRef(0);
  const lastTextRef = useRef("");
  const endAtRef = useRef(0);
  const lastTextAtRef = useRef(0);
  // What the interviewer said that was not a question. Kept (capped) so the
  // next real question still has its context, and so Ctrl+0 can send it.
  const contextRef = useRef("");
  // When an answer was last asked for. For a while after it, a short phrase
  // is most likely a follow-up question ("your notice period"), so the
  // detector is more lenient. Acknowledgements in between ("okay, good") do
  // not end that; a real statement does.
  const afterAnswerRef = useRef(0);
  // When listening started, for the stricter first seconds of a call.
  const liveStartedAtRef = useRef(0);
  // A finished question is answered almost at once; a fragment ("how would
  // you design a…") waits, because the speaker is probably still going.
  const END_GRACE_MS = 200;
  const UNFINISHED_GRACE_MS = 1200;
  const AFTER_ANSWER_MS = 30000;
  // The fallback for when the engine sends no end-of-speech at all. An
  // unfinished question is never answered from it while the speaker may
  // still be talking — only after a much longer silence.
  const IDLE_FALLBACK_MS = 3000;
  const UNFINISHED_IDLE_MS = 6000;
  const EARLY_CALL_MS = 20000;
  const CONTEXT_CHARS = 600;
  const asrConfidence = audio.speechMeta.confidence;
  const detectorContext = useCallback((): QuestionContext => ({
    afterAnswer: afterAnswerRef.current > 0 && Date.now() - afterAnswerRef.current < AFTER_ANSWER_MS,
    earlyInCall: Date.now() - liveStartedAtRef.current < EARLY_CALL_MS,
    confidence: asrConfidence ?? undefined,
  }), [asrConfidence]);
  // The page that shows a question while it is still being formed.
  const [pendingId, setPendingId] = useState<string | null>(null);
  const pendingIdRef = useRef<string | null>(null);
  const setPending = useCallback((id: string | null) => {
    pendingIdRef.current = id;
    setPendingId(id);
  }, []);
  const dropPendingPage = useCallback(() => {
    const id = pendingIdRef.current;
    if (!id) return;
    setPending(null);
    setPages(prev => prev.filter(p => p.id !== id));
  }, [setPending]);
  // Stable refs so the timers never see a stale closure.
  const askLiveRef = useRef(askLive);
  useEffect(() => { askLiveRef.current = askLive; }, [askLive]);
  const liveActiveRef = useRef(liveActive);
  useEffect(() => { liveActiveRef.current = liveActive; }, [liveActive]);
  const isStreamingRef = useRef(isStreaming);
  useEffect(() => { isStreamingRef.current = isStreaming; }, [isStreaming]);

  // The timers below must see the transcript as it is when they fire, not as
  // it was when they were armed.
  const liveTextRef = useRef("");
  liveTextRef.current = audio.liveText;

  useEffect(() => {
    if (graceTimerRef.current) { clearTimeout(graceTimerRef.current); graceTimerRef.current = null; }
    if (idleTimerRef.current) { clearTimeout(idleTimerRef.current); idleTimerRef.current = null; }

    const text = audio.liveText.trim();
    const textChanged = text !== lastTextRef.current;
    const endEvent = audio.endOfSpeech !== lastEndRef.current;
    const startedEvent = audio.speechStarted !== lastStartedRef.current;
    if (textChanged) {
      lastTextRef.current = text;
      lastTextAtRef.current = Date.now();
    }
    if (endEvent) {
      lastEndRef.current = audio.endOfSpeech;
      endAtRef.current = Date.now();
    }
    if (startedEvent) lastStartedRef.current = audio.speechStarted;
    // An end-of-speech is pending when one has just arrived (the engine's
    // speech_final normally arrives together with the final words, so that
    // counts), or when one arrived while an answer was still being written.
    // Words that arrive afterwards cancel it: the speaker had not finished.
    endPendingRef.current = endEvent || (endPendingRef.current && !textChanged && !!text);

    if (!liveActive || !autoAI || !text) return;
    // An answer is still being written: leave the transcript alone. This
    // effect re-runs when streaming ends and re-arms what is pending.
    if (isStreaming) return;
    // Never act on words the engine has not finalised yet.
    if (!audio.liveFinal.trim()) return;

    const context = detectorContext();
    const verdict = detectQuestion(text, context);
    const complete = verdict.complete;

    // The moment the words look like a question, show them on a page of
    // their own ("forming question") and keep it up to date as they arrive.
    if (!pendingIdRef.current) {
      if (verdict.isQuestion) {
        const id = uuidv4();
        setPending(id);
        const onNewest = !settingsOpenRef.current && pagesLenRef.current - 1 - pageIndexRef.current <= 0;
        if (canAutoJump({ enabled: settings.autoJumpAnswers ?? true, onNewest, idleMs: Date.now() - lastInteractionRef.current })) {
          jumpToIdRef.current = id;
        }
        setPages(prev => [...prev, { id, question: text, answer: "", streaming: true, kind: "live", pending: true }]);
      }
    } else {
      const id = pendingIdRef.current;
      setPages(prev => prev.map(p => (p.id === id ? { ...p, question: text } : p)));
    }

    const fire = (detectedAt: number) => {
      if (!liveActiveRef.current || isStreamingRef.current) return;
      const current = liveTextRef.current.trim();
      if (!current) return;
      audio.clearLiveText();
      lastTextRef.current = "";
      endPendingRef.current = false;
      const reuseId = pendingIdRef.current ?? undefined;
      setPending(null);
      // The verdict on the text as it stands when the answer is due — words
      // that arrived during the grace have already cancelled the timer.
      const now = detectorContext();
      const decided = detectQuestion(current, now);
      if (useStore.getState().settings.detectorLog) {
        appendDetectorLog({
          at: Date.now(),
          text: current,
          isQuestion: decided.isQuestion,
          confidence: decided.confidence,
          reason: decided.reason,
          complete: decided.complete,
          afterAnswer: !!now.afterAnswer,
          earlyInCall: !!now.earlyInCall,
          asrConfidence: asrConfidence,
        });
      }
      if (!decided.isQuestion) {
        // It stopped looking like a question: take the page down again.
        if (reuseId) setPages(prev => prev.filter(p => p.id !== reuseId));
        // Small talk or a statement — not worth a model call. Keep it as
        // context for the next question (capped) and wait for more speech.
        const kept = `${contextRef.current} ${current}`.trim();
        contextRef.current = kept.length > CONTEXT_CHARS ? kept.slice(-CONTEXT_CHARS) : kept;
        // "Okay, good" between an answer and its follow-up changes nothing;
        // a real statement means the conversation has moved on.
        if (decided.reason !== "filler" && decided.reason !== "small-talk") afterAnswerRef.current = 0;
        return;
      }
      const question = contextRef.current ? `${contextRef.current}\n${current}` : current;
      contextRef.current = "";
      afterAnswerRef.current = Date.now();
      // Not an explicit jump: the answer is generated in the background, and
      // The auto-jump rule decides whether it takes the view.
      askLiveRef.current(question, false, detectedAt, reuseId);
    };

    if (endPendingRef.current) {
      endPendingRef.current = false;
      // A finished question is answered as soon as the engine says the
      // speaker has stopped. A fragment waits, and so does a question the
      // speaker has already started talking over.
      const grace = complete && !startedEvent ? END_GRACE_MS : UNFINISHED_GRACE_MS;
      graceTimerRef.current = setTimeout(() => fire(endAtRef.current), grace);
    }
    idleTimerRef.current = setTimeout(
      () => fire(lastTextAtRef.current),
      complete ? IDLE_FALLBACK_MS : UNFINISHED_IDLE_MS,
    );
  }, [audio.liveText, audio.liveFinal, audio.endOfSpeech, audio.speechStarted, asrConfidence, detectorContext, liveActive, autoAI, isStreaming, settings.autoJumpAnswers, setPending]);

  // A dropped connection loses the words a pending question was made of,
  // so that page goes with them instead of waiting for speech that may never
  // be finalised.
  useEffect(() => {
    if (audio.reconnecting) dropPendingPage();
  }, [audio.reconnecting, dropPendingPage]);

  // ── Toggle Live Mode (AI Answer tab click) ──────────────────────────────────
  const handleToggleLive = useCallback(async () => {
    if (liveActive) {
      audio.stopInterview();
      dropPendingPage();
      setLiveActive(false);
      return;
    }
    if (!audio.isModelReady) {
      setError(useStore.getState().settings.transcriptionEngine === "tinyasr"
        ? "TinyASR model not downloaded — download it in Settings (free, about 32 MB)."
        : audio.downloadProgress !== null
          ? `Transcription engine downloading (${audio.downloadProgress}%). Please wait...`
          : "Deepgram API key missing — add it in Settings.");
      return;
    }
    // Answers already on screen stay where they are; the user may still be reading.
    contextRef.current = "";
    afterAnswerRef.current = 0;
    liveStartedAtRef.current = Date.now();
    // A new call may be finished again.
    finishedRef.current = false;
    setLiveActive(true);
    // Used to fire-and-forget this — if capture genuinely failed to start
    // (getDisplayMedia rejected, zero audio tracks), liveActive stayed stuck
    // true with nothing telling the UI, so "Listening…" pulsed forever with
    // no error and no way to tell it apart from real silence.
    const started = await audio.startInterview();
    if (!started) {
      dropPendingPage();
      setLiveActive(false);
      setError("Couldn't start listening — check Windows Sound Settings for a working default playback device, then try again.");
    }
  }, [liveActive, audio, setError, dropPendingPage]);

  // ── Send to AI — answer what is being said right now, and show it ───────────
  // Ctrl+0 always asks, whatever the question detector thought. When nothing
  // is being said right now it sends what was last set aside as context.
  const handleManualSend = useCallback(async () => {
    // Ask the engine to finalise what it has heard (and wait up to 500 ms
    // for the result) so the last words before Ctrl+0 are part of the question.
    const t = (await audio.finalize()).trim() || contextRef.current;
    if (!t) return;
    // Something was sent by hand: the detector log records which verdict this
    // send corrected (or was asked again after).
    markManualSend();
    const reuseId = pendingIdRef.current ?? undefined;
    setPending(null);
    audio.clearLiveText();
    contextRef.current = "";
    lastTextRef.current = "";
    endPendingRef.current = false;
    afterAnswerRef.current = Date.now();
    askLive(t, true, Date.now(), reuseId);
  }, [audio, askLive, setPending]);

  // ── Ctrl+N — go to the newest answer ────────────────────────────────────────
  // A new answer never replaces the one on screen by itself, so this is how the
  // user moves on once the next one has arrived.
  const handleNextQuestion = useCallback(() => {
    setPageIndex(pages.length - 1);
  }, [pages.length]);

  // ── Screen Analysis ─────────────────────────────────────────────────────────
  const handleScreenAnalysis = useCallback(async () => {
    const detectedAt = Date.now();
    try {
      // A screenshot request takes over from whatever is being generated.
      if (abortControllerRef.current) {
        abortControllerRef.current.abort();
        abortControllerRef.current = null;
        setIsStreaming(false);
      }
      // Pause live audio mode if currently running so feature calls never collide
      if (liveActive) {
        audio.stopInterview();
        setLiveActive(false);
      }
      setError(null);
      pendingShotsRef.current = [];
      const rawB64 = await window.cloakiq.captureFullscreen();
      const compressedB64 = await compressScreenshot(rawB64);
      // interviewSession carries the candidate's custom instructions / job
      // description / profile — this used to be omitted here, so Screen
      // Analysis silently ignored any custom instructions the user set in
      // Interview Setup (only the live "AI Answer" path included them).
      addPage("screen", "", buildPrompt(interviewSession), { screenshot: compressedB64, maxTokens: 1400, jump: true, detectedAt });
    } catch { setError("Failed to capture screen."); }
  }, [addPage, setError, liveActive, audio, setIsStreaming, interviewSession]);

  // ── Tab change ──────────────────────────────────────────────────────────────
  const handleTabChange = useCallback((tab: InterviewTab) => {
    // Abort any active AI stream when switching tabs to avoid feature collisions
    if (abortControllerRef.current) {
      abortControllerRef.current.abort();
      abortControllerRef.current = null;
      setIsStreaming(false);
    }

    // Stop live audio listening when switching away from AI Answer tab
    if (tab !== "ai" && liveActive) {
      audio.stopInterview();
      dropPendingPage();
      setLiveActive(false);
    }

    setActiveTab(tab);
    // Note: TopBar's handleTabClick already calls onScreenAnalysis() directly when
    // the Screen tab is clicked (same pattern as "ai" calling onToggleLive()) — this
    // function used to ALSO trigger handleScreenAnalysis() here, so every single
    // click fired two full capture+AI cycles back to back, racing each other and
    // causing the just-shown answer to get wiped and replaced mid-flight.
  }, [liveActive, audio, setIsStreaming, dropPendingPage]);

  // ── Page navigation ─────────────────────────────────────────────────────────
  const totalPages = pages.length;
  // Clamp so a removed page can never leave the view on a blank screen.
  const safePageIndex = Math.min(pageIndex, Math.max(0, totalPages - 1));
  pagesLenRef.current = totalPages;
  pageIndexRef.current = safePageIndex;
  settingsOpenRef.current = settingsOpen;
  const activePage = pages[safePageIndex] ?? null;
  // Answers that arrived after the one on screen — the "N new" badge.
  const newerCount = totalPages - 1 - safePageIndex;
  const sectioned = activePage?.answer ? parseAnswerSections(activePage.answer) : null;
  // Answer text size (12 / 16 / 20 / 24 px).
  const answerFontSize = settings.answerFontSize ?? 16;

  // An answer the user explicitly asked for is shown as soon as it starts.
  useEffect(() => {
    const id = jumpToIdRef.current;
    if (!id) return;
    jumpToIdRef.current = null;
    const idx = pages.findIndex(p => p.id === id);
    if (idx >= 0) setPageIndex(idx);
  }, [pages]);

  // A different page starts at the top; a streaming answer scrolls along with itself.
  useEffect(() => { bodyRef.current?.scrollTo({ top: 0 }); }, [activePage?.id, activeTab]);
  useEffect(() => {
    if (!activePage?.streaming) return;
    const body = bodyRef.current;
    body?.scrollTo({ top: body.scrollHeight, behavior: "smooth" });
  }, [activePage?.answer, activePage?.streaming]);

  // Bare Left/Right arrow Q-navigation — only fires while the overlay window has
  // keyboard focus (unlike Ctrl+8/Ctrl+2, which work from anywhere via a global
  // shortcut).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return;
      if (e.key === "ArrowLeft") setPageIndex(p => Math.max(0, p - 1));
      if (e.key === "ArrowRight") setPageIndex(p => Math.min(Math.max(0, totalPages - 1), p + 1));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [totalPages]);

  const handleFollowUpSubmit = useCallback((text: string) => {
    const q = text.trim();
    if (!q) return;
    setFollowUpText("");
    addPage("follow-up", q, buildFollowUpPrompt(q, interviewSession), { maxTokens: 700, jump: true, detectedAt: Date.now() });
  }, [addPage, interviewSession]);

  // When the session was saved to history, so a later vote still finds it.
  const savedSessionAtRef = useRef<number | null>(null);

  // A change to one exchange (its vote, its mark) is written to the
  // session's question-and-answer record and, when the session has already
  // been saved, to the saved copy as well.
  const persistQaPatch = useCallback((pageId: string, patch: Partial<QAPair>) => {
    const at = savedSessionAtRef.current ?? sessionStartRef.current;
    void (async () => {
      try {
        const h = await window.cloakiq.getHistory();
        const session = h.find((x: any) => x.timestamp === at);
        const saved = session?.qaHistory?.find((q: any) => q.id === pageId);
        if (!session || !saved) return;
        Object.assign(saved, patch);
        await window.cloakiq.saveHistory(h);
        useStore.getState().setHistory(h);
      } catch { /* best-effort */ }
    })();
  }, []);

  // The user's verdict on an answer. It is stored with the question-and-
  // answer record and never leaves the machine.
  const setVote = useCallback((pageId: string, vote: AnswerVote | undefined) => {
    setPages(prev => prev.map(p => (p.id === pageId ? { ...p, vote } : p)));
    const qa = sessionQARef.current.find(q => q.id === pageId);
    if (qa) qa.vote = vote;
    const list = sessionQARef.current;
    useStore.getState().setVoteCount({
      up: list.filter(q => q.vote === "up").length,
      down: list.filter(q => q.vote === "down").length,
    });
    persistQaPatch(pageId, { vote });
  }, [persistQaPatch]);

  // Mark an answer as important (up to ten marks per session).
  const [pickerOpen, setPickerOpen] = useState(false);
  const toggleMark = useCallback((pageId: string) => {
    setPages(prev => {
      const page = prev.find(p => p.id === pageId);
      if (!page) return prev;
      const next = !page.marked;
      // A mark can only be added while fewer than ten are in use.
      if (next && !canMark(prev.map(p => ({ id: p.id, question: p.question, answer: p.answer, marked: !!p.marked })))) return prev;
      const qa = sessionQARef.current.find(q => q.id === pageId);
      if (qa) qa.marked = next;
      persistQaPatch(pageId, { marked: next });
      return prev.map(p => (p.id === pageId ? { ...p, marked: next } : p));
    });
  }, [persistQaPatch]);
  const pickerItems: PickerItem[] = pages.map(p => ({
    id: p.id, question: p.question, answer: p.answer, marked: !!p.marked, streaming: p.streaming, pending: p.pending,
  }));

  const saveSessionToHistory = useCallback(async (): Promise<number | null> => {
    const qaList = sessionQARef.current;
    // A call that only produced a transcript is still worth keeping: it is
    // what the notes are written from, and it can be exported.
    if (!qaList.length && !audio.transcript.length) return null;
    const duration = Math.round((Date.now() - sessionStartRef.current) / 1000);
    // Determine interviewType: if any ai-answer feature used, mark as live-interview
    const hasLive = featuresUsedRef.current.has("ai-answer");
    const sessionEntry = {
      id: uuidv4(),
      timestamp: sessionStartRef.current,
      solution: qaList[0]?.answer || "",
      provider: settings.activeProvider,
      model: settings.activeModel,
      interviewType: sessionMode(interviewSession) === "call" ? "call" : hasLive ? "live-interview" : "general",
      mode: sessionMode(interviewSession),
      companyName: interviewSession?.companyName || "",
      position: interviewSession?.position || "",
      durationSeconds: duration,
      featuresUsed: Array.from(featuresUsedRef.current) as ("ai-answer" | "screen" | "chat")[],
      qaHistory: qaList,
      transcript: audio.transcript,
    };
    addToHistory(sessionEntry);
    savedSessionAtRef.current = sessionEntry.timestamp;
    try {
      const h = await window.cloakiq.getHistory();
      // Deduplicate: remove any existing entry with same session start timestamp
      const filtered = h.filter((x: any) => x.timestamp !== sessionEntry.timestamp && x.id !== sessionEntry.id);
      await window.cloakiq.saveHistory([sessionEntry, ...filtered]);
    } catch { /* best-effort */ }
    // Reset tracking for next session
    sessionStartRef.current = Date.now();
    featuresUsedRef.current = new Set();
    sessionQARef.current = [];
    return sessionEntry.timestamp;
  }, [settings, interviewSession, addToHistory, audio.transcript]);

  const handleRestart = useCallback(() => {
    abortControllerRef.current?.abort();
    // Fix: null out ref after abort to prevent double-abort
    abortControllerRef.current = null;
    if (graceTimerRef.current) clearTimeout(graceTimerRef.current);
    if (idleTimerRef.current) clearTimeout(idleTimerRef.current);
    endPendingRef.current = false;
    lastTextRef.current = "";
    contextRef.current = "";
    setPending(null);
    setIsStreaming(false);
    resetSession();
    audio.stopInterview();
    audio.clearTranscript();
    setLiveActive(false);
    setPages([]);
    setPageIndex(0);
    jumpToIdRef.current = null;
    pendingShotsRef.current = [];
    // A fresh session starts here: Ctrl+G is "start over", not "clear the view".
    sessionStartRef.current = Date.now();
    featuresUsedRef.current = new Set();
    sessionQARef.current = [];
  }, [resetSession, setIsStreaming, audio, setPending]);

  // The call is over: save the session, then write the AI notes from the
  // transcript. `leave` also returns to the home screen, where the notes show.
  const { generate: generateNotes } = useNotesActions();
  const transcriptRef = useRef<TranscriptSegment[]>(audio.transcript);
  transcriptRef.current = audio.transcript;
  // A call that was ended on purpose must not be finished a second time when
  // the screen unmounts.
  const finishedRef = useRef(false);
  const finishSession = useCallback((leave: boolean) => {
    const segments = audio.transcript;
    const timestamp = sessionStartRef.current;
    const worthSaving = sessionQARef.current.length > 0 || segments.length > 0;
    finishedRef.current = true;
    if (worthSaving) {
      void saveSessionToHistory();
      // A regular call uses the call template; an interview the interview one.
      void generateNotes(segments, interviewSession?.mode === "call" ? "call" : "interview", timestamp);
    }
    handleRestart();
    if (leave) {
      useStore.getState().setAppScreen("home");
    }
  }, [audio.transcript, saveSessionToHistory, generateNotes, handleRestart, interviewSession]);
  const saveSessionToHistoryRef = useRef(saveSessionToHistory);
  saveSessionToHistoryRef.current = saveSessionToHistory;
  const interviewSessionRef = useRef(interviewSession);
  interviewSessionRef.current = interviewSession;
  // Leaving the interview screen some other way (the screen is replaced or the
  // app moves on) finishes the call the same way, once.
  useEffect(() => () => {
    if (finishedRef.current || !transcriptRef.current.length) return;
    finishedRef.current = true;
    const timestamp = sessionStartRef.current;
    void saveSessionToHistoryRef.current();
    void generateNotes(transcriptRef.current, interviewSessionRef.current?.mode === "call" ? "call" : "interview", timestamp);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const finishSessionRef = useRef(finishSession);
  finishSessionRef.current = finishSession;

  // The meeting prompt needs to know whether the app is listening.
  useEffect(() => {
    useStore.getState().setIsLive(liveActive);
    // Leaving the interview screen ends the call, so the store must not keep
    // saying the app is listening.
    return () => { useStore.getState().setIsLive(false); };
  }, [liveActive]);
  const toggleLiveRef = useRef(handleToggleLive);
  toggleLiveRef.current = handleToggleLive;
  // Listening was asked for (the prompt, or the always-start setting).
  // It starts only once the main process says the screen source is warmed up,
  // so nothing has to lift the capture exclusion in the middle of the call.
  useEffect(() => {
    // Also waits for the transcription engine itself: a screen that has only
    // just opened has not finished checking the Deepgram key yet.
    if (!autoStartLive || !audioReady || !audio.isModelReady || liveActive) return;
    useStore.getState().setAutoStartLive(false);
    void toggleLiveRef.current();
  }, [autoStartLive, audioReady, audio.isModelReady, liveActive]);
  // The meeting ended and the user chose to stop and save.
  useEffect(() => {
    if (!endCallRequested) return;
    useStore.getState().setEndCallRequested(false);
    finishSessionRef.current(true);
  }, [endCallRequested]);

  const goHome = useCallback(() => {
    useStore.getState().setAppScreen("home");
  }, []);

  // Window opacity from the live bar. The value is saved (debounced), so
  // it survives a restart; capture exclusion is unaffected by opacity.
  const opacityTimer = useRef<number | undefined>(undefined);
  const handleOpacity = useCallback((v: number) => {
    updateSettings({ opacity: v });
    window.cloakiq.setOpacity(v);
    window.clearTimeout(opacityTimer.current);
    opacityTimer.current = window.setTimeout(() => {
      window.cloakiq.saveSettings(useStore.getState().settings);
    }, 250);
  }, [updateSettings]);

  // Export the current session's transcript to Downloads (no native
  // dialog) or copy it to the clipboard.
  const [exportPath, setExportPath] = useState<string | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);
  const [transcriptCopied, setTranscriptCopied] = useState(false);
  const exportInput = useCallback(() => ({
    startedAt: sessionStartRef.current,
    durationSeconds: Math.round((Date.now() - sessionStartRef.current) / 1000),
    companyName: interviewSession?.companyName,
    position: interviewSession?.position,
    transcript: audio.transcript,
    qa: sessionQARef.current,
    mode: sessionMode(interviewSession),
  }), [interviewSession, audio.transcript]);
  const handleExport = useCallback(async () => {
    setExportError(null);
    const result = await saveTranscript(exportInput());
    if (result.ok && result.path) setExportPath(result.path);
    else setExportError(result.error || "the file could not be written");
  }, [exportInput]);
  const handleCopyTranscript = useCallback(async () => {
    if (!(await copyTranscript(exportInput()))) return;
    setTranscriptCopied(true);
    setTimeout(() => setTranscriptCopied(false), 2000);
  }, [exportInput]);

  // Files attached to the next chat message. They are read on the device
  // and stay there; only their text (or the image itself) goes to the model.
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [attachError, setAttachError] = useState<string | null>(null);
  const [attachBusy, setAttachBusy] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const handleAttachFiles = useCallback(async (list: FileList | File[]) => {
    const files = Array.from(list);
    setAttachError(null);
    if (!files.length) return;
    if (attachments.length + files.length > ATTACHMENT_MAX_FILES) {
      setAttachError(`Up to ${ATTACHMENT_MAX_FILES} files can be attached to one message.`);
      return;
    }
    setAttachBusy(true);
    try {
      const read: Attachment[] = [];
      for (const file of files) read.push(await readAttachment(file));
      setAttachments(prev => [...prev, ...read]);
    } catch (err) {
      setAttachError(err instanceof Error ? err.message : "We couldn't read that file.");
    } finally {
      setAttachBusy(false);
    }
  }, [attachments.length]);

  const handleChatSend = useCallback(async (text: string, files: Attachment[] = []) => {
    const question = text.trim();
    if ((!question && !files.length) || chatStreaming) return;
    featuresUsedRef.current.add("chat");
    const detectedAt = Date.now();
    const image = firstAttachmentImage(files);
    const userMsg = {
      role: "user" as const,
      text: question,
      files: files.map(f => `${f.name} · ${formatBytes(f.size)}`),
    };
    setChatMessages(prev => [...prev, userMsg]);
    setChatInput("");
    setAttachments([]);
    setAttachError(null);
    setChatStreaming(true);

    const activeKey = activeProviderKey(settings);
    if (!activeKey) {
      setChatMessages(prev => [...prev, {
        role: "assistant",
        text: isProviderDisabled(settings, settings.activeProvider)
          ? `${settings.activeProvider} is deactivated. Open Settings → API Keys and activate a provider.`
          : `No API key for ${settings.activeProvider}. Open Settings to add one.`,
      }]);
      setChatStreaming(false);
      return;
    }

    // Chat answers are timed too (they are never hedged).
    const requestAt = Date.now();
    let firstTokenAt: number | null = null;
    let attempt: AttemptInfo = { provider: settings.activeProvider as ProviderName, model: settings.activeModel, attempt: 0 };
    let fallbackReason = "";
    const chatRecord = (doneAt: number | null, reason: string): LatencyRecord => finalizeLatency({
      id: uuidv4(),
      kind: "chat",
      detectedAt,
      requestAt,
      firstTokenAt,
      doneAt,
      provider: attempt.provider,
      model: attempt.model,
      fallback: attempt.attempt > 0,
      reason,
      hedged: false,
    });

    try {
      // The last four messages are enough context for a chat reply.
      const history = chatMessages.slice(-4).map(m => ({ role: m.role, content: m.text }));
      const stream = streamWithFallback(
        settings.activeProvider as ProviderName,
        {
          prompt: buildChatPrompt(buildAttachmentPrompt(question, files), interviewSession), messages: history, model: settings.activeModel, apiKey: activeKey, maxTokens: 2048,
          // An attached image is sent the same way a screenshot is.
          base64Image: image,
          mimeType: image?.includes("image/jpeg") ? "image/jpeg" : "image/png",
          // Same "stalled connection hangs the chat input forever" gap as the
          // main AI-answer path — chat has no cancel button, so this timeout
          // is its only way out of a dead request.
          signal: AbortSignal.timeout(60000),
          // Chat keeps medium reasoning effort: depth matters more than
          // the first word here.
          reasoningEffort: "medium",
        },
        usableApiKeys(settings),
        settings.autoSwitchProvider ?? true,
        (event) => {
          fallbackReason = event.reason;
          setFallbackNotice(
            event.reason === "vision"
              ? `👁️ ${event.from} can't see screenshots — this answer used ${event.to} instead.`
              : `⚠️ ${describeFailure(event)} — this answer used ${event.to} instead.`,
          );
        },
        settings.modelSpeed,
        (info) => { attempt = info; },
        settings.modelSpeedAt,
      );

      let full = "";
      let pending = "";
      let flushTimer: ReturnType<typeof setTimeout> | null = null;
      const flush = () => {
        if (flushTimer) { clearTimeout(flushTimer); flushTimer = null; }
        if (!pending) return;
        const add = pending;
        pending = "";
        setChatMessages(prev => [
          ...prev.slice(0, -1),
          { role: "assistant", text: (prev[prev.length - 1]?.text || "") + add },
        ]);
      };
      setChatMessages(prev => [...prev, { role: "assistant", text: "" }]);
      for await (const chunk of stream) {
        if (firstTokenAt === null) firstTokenAt = Date.now();
        full += chunk;
        pending += chunk;
        if (!flushTimer) flushTimer = setTimeout(flush, 50);
      }
      flush();
      setChatMessages(prev => [
        ...prev.slice(0, -1),
        { role: "assistant", text: full },
      ]);
      // Save chat Q&A to session history
      const record = chatRecord(Date.now(), fallbackReason || "ok");
      recordLatency(record);
      const asked = question || `Attached: ${files.map(f => f.name).join(", ")}`;
      sessionQARef.current.push({ question: asked, answer: full, feature: "chat", timestamp: Date.now(), latency: record });
    } catch (err) {
      recordLatency(chatRecord(Date.now(), "failed"));
      setChatMessages(prev => [...prev, { role: "assistant", text: `Error: ${err instanceof Error ? err.message : "AI failed"}` }]);
    } finally {
      setChatStreaming(false);
    }
  }, [chatStreaming, chatMessages, settings, setFallbackNotice, interviewSession]);

  // Force show window, opacity 1, on mount when entering interview screen
  useEffect(() => {
    window.cloakiq.setOpacity(1);
    window.cloakiq.show();
  }, []);

  // Hotkeys — all of these arrive as IPC events from Electron's system-wide
  // globalShortcut registrations (electron/hotkeys.ts), so they work regardless
  // of which window has OS focus (Zoom, the browser, the IDE). Renderer-side
  // `window.addEventListener('keydown', ...)` handlers used to be registered
  // here for Ctrl+N/Ctrl+0/Ctrl+E/Ctrl+8/Ctrl+2, which only fired while this
  // (usually invisible) overlay window itself happened to have keyboard focus —
  // effectively never during a real interview.
  useEffect(() => {
    // Ctrl+E / Ctrl+Shift+S / Ctrl+Shift+Enter (main process) both funnel through
    // here. Same compression as handleScreenAnalysis (imageCompressor defaults) so
    // both capture paths send an identical, text-legible payload (this used to be
    // sent uncompressed for the hotkey path only, several times larger).
    const offScreenshot = window.cloakiq.onScreenshot((b64) => {
      const job = (async () => {
        const compressed = await compressScreenshot(b64);
        pendingShotsRef.current = [...pendingShotsRef.current, compressed];
      })().catch(() => { /* a screenshot that will not decode is simply not queued */ });
      pendingShotJobRef.current = job;
    });

    // Ctrl+Enter — answer whatever is already captured or being said.
    const offSolve = window.cloakiq.onSolve(async () => {
      // The main process sends "solve" 100 ms after "screenshot"; compression can
      // take longer than that, so wait for it before deciding there is nothing.
      await pendingShotJobRef.current;
      const shots = pendingShotsRef.current;
      if (shots.length > 0) {
        pendingShotsRef.current = [];
        addPage("screen", "", buildPrompt(interviewSession), { screenshot: shots[shots.length - 1], maxTokens: 1400, jump: true, detectedAt: Date.now() });
        return;
      }
      const said = audio.liveText.trim();
      if (liveActive && said) {
        handleManualSend();
        return;
      }
      setError("Nothing to answer yet — press Ctrl+E to capture the screen, or start AI Answer to listen.");
    });
    const offStartOver = window.cloakiq.onStartOver(() => finishSessionRef.current(false));

    // Ctrl+E capture failing (e.g. desktopCapturer erroring) used to only log
    // to the terminal — invisible in a packaged app, so it looked exactly
    // like the hotkey silently doing nothing.
    const offCaptureError = window.cloakiq.onCaptureError((message) => setError(message));

    // Ctrl+N — go to the newest answer
    const offNextQuestion = window.cloakiq.onNextQuestion(handleNextQuestion);

    // Ctrl+0 — Send to AI (skip waiting for silence detection)
    const offManualSend = window.cloakiq.onManualSend(() => {
      if (liveActive) void handleManualSend();
    });

    // Ctrl+8 — previous answer
    const offPrevQuestion = window.cloakiq.onPrevQuestion(() => {
      setPageIndex(p => Math.max(0, p - 1));
    });

    // Ctrl+2 — next answer
    const offNextQuestionPage = window.cloakiq.onNextQuestionPage(() => {
      setPageIndex(p => Math.min(Math.max(0, totalPages - 1), p + 1));
    });

    return () => {
      offScreenshot();
      offSolve();
      offStartOver();
      offCaptureError();
      offNextQuestion();
      offManualSend();
      offPrevQuestion();
      offNextQuestionPage();
    };
  }, [addPage, handleNextQuestion, handleManualSend, liveActive, audio.liveText, totalPages, interviewSession]);

  // ── Overlay layout ──────────────────────────────────────────────────────────
  // The window can be anything from 400×300 up to the whole screen, so the
  // transcript panel is drawn beside the answer when there is room for both,
  // above it when there is not, and not at all when the window is too narrow
  // for two panels or too short to stack them without squeezing the answer
  // out of existence.
  const [windowSize, setWindowSize] = useState(() => ({ width: window.innerWidth, height: window.innerHeight }));
  useEffect(() => {
    const onResize = () => setWindowSize({ width: window.innerWidth, height: window.innerHeight });
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  const windowWidth = windowSize.width;
  const windowHeight = windowSize.height;
  const [transcriptOpen, setTranscriptOpen] = useState(true);
  const transcriptLayout = windowWidth >= 900 ? "side" : "stack";
  const transcriptAvailable = transcriptLayout === "side" || (windowWidth >= 580 && windowHeight >= 420);
  const transcriptVisible = transcriptOpen && transcriptAvailable;
  const [timer, setTimer] = useState(0);
  useEffect(() => {
    const iv = setInterval(() => setTimer(t => t + 1), 1000);
    return () => clearInterval(iv);
  }, []);
  const answerStatus = activePage?.streaming ? "answering"
    : activePage?.pending ? "forming"
    : liveActive ? "listening"
    : totalPages > 0 ? "done"
    : "ready";

  const chatPanel = (
    <div className="flex flex-col h-full">
      {chatMessages.length === 0 ? (
        <div className="flex-1 flex flex-col items-center justify-center gap-3 text-center">
          <div className="text-3xl">💬</div>
          <p className="text-[15px] font-semibold" style={{ color: TEXT_2 }}>Chat with CloakIQ</p>
          <p className="text-[13px]" style={{ color: TEXT_3 }}>Ask anything — coding, interview prep, explanations...</p>
        </div>
      ) : (
        <div className="answer-text flex flex-col gap-4 pb-2" style={{ fontSize: `${answerFontSize}px` }}>
          {chatMessages.map((msg, i) => (
            <div key={i} className={`flex flex-col gap-1.5 ${msg.role === "user" ? "items-end" : "items-start"}`}>
              <span
                className="text-[10px] font-semibold uppercase tracking-[0.08em]"
                style={{ color: msg.role === "user" ? ACCENT : TEXT_3 }}
              >
                {msg.role === "user" ? "You" : <span className="inline-flex items-center gap-1"><CloakLogo size={14} variant="calm" alt="" /> CloakIQ</span>}
              </span>
              {msg.role === "user" ? (
                <div
                  className="max-w-[85%] rounded-[16px] rounded-tr-[4px] px-4 py-2.5 text-[0.93em] leading-relaxed"
                  style={{ background: SURFACE_3, color: TEXT, border: `0.5px solid ${HAIRLINE}` }}
                >
                  {msg.text}
                  {msg.files && msg.files.length > 0 && (
                    <div className="flex flex-wrap gap-1 mt-1">
                      {msg.files.map((f, j) => (
                        <span key={j} className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-[0.7em]" style={{ color: TEXT_2, background: "rgba(255,255,255,0.06)" }}>📎 {f}</span>
                      ))}
                    </div>
                  )}
                </div>
              ) : (
                <div className="w-full rounded-[16px] overflow-hidden" style={{ background: SURFACE_2, border: `0.5px solid ${HAIRLINE}` }}>
                  <SolutionCard content={msg.text} isStreaming={chatStreaming && i === chatMessages.length - 1 && msg.text === ""} />
                </div>
              )}
            </div>
          ))}
          {chatStreaming && chatMessages[chatMessages.length - 1]?.role === "assistant" && chatMessages[chatMessages.length - 1]?.text === "" && (
            <div className="flex items-center gap-2">
              <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT }} />
              <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT, animationDelay: "0.2s" }} />
              <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT, animationDelay: "0.4s" }} />
            </div>
          )}
        </div>
      )}
    </div>
  );

  const inputStyle = {
    background: SURFACE_2,
    border: `0.5px solid ${HAIRLINE}`,
    color: TEXT,
  };
  const inputClass = "w-full rounded-full pl-4 pr-12 py-2.5 text-[14px] placeholder:text-white/30 focus:outline-none transition-colors disabled:opacity-40";

  const panelFooter = (
    <div className="flex-none px-4 py-3" style={{ borderTop: `0.5px solid ${HAIRLINE}` }}>
      {/* Export what has been said and answered so far. */}
      {activeTab !== "chat" && (pages.length > 0 || audio.transcript.length > 0) && (
        <div className="flex items-center gap-2 mb-2">
          <button
            data-testid="export-transcript"
            onClick={() => { void handleExport(); }}
            className="shrink-0 px-2.5 h-6 rounded-full text-[10px] font-medium transition-colors"
            style={{ color: TEXT_2, border: `0.5px solid ${HAIRLINE}` }}
          >⬇ Export transcript</button>
          <button
            onClick={() => { void handleCopyTranscript(); }}
            className="shrink-0 px-2.5 h-6 rounded-full text-[10px] font-medium transition-colors"
            style={{ color: transcriptCopied ? ACCENT : TEXT_2, border: `0.5px solid ${HAIRLINE}` }}
          >{transcriptCopied ? "✓ Copied" : "📋 Copy"}</button>
          {exportPath && (
            <span data-testid="export-path" className="min-w-0 truncate text-[10px]" style={{ color: TEXT_3 }} title={exportPath}>Saved to {exportPath}</span>
          )}
          {exportError && (
            <span className="min-w-0 truncate text-[10px]" style={{ color: RED }} title={exportError}>Export failed: {exportError}</span>
          )}
        </div>
      )}
      {activeTab === "chat" ? (
        <div className="flex flex-col gap-1.5">
          {/* The attached files, and anything that went wrong reading them. */}
          {(attachments.length > 0 || attachError) && (
            <div className="flex flex-wrap items-center gap-1.5">
              {attachments.map((a) => (
                <span
                  key={a.id}
                  data-testid="attachment-chip"
                  className="inline-flex items-center gap-1.5 px-2 py-1 rounded-full text-[10px] font-medium"
                  style={{ color: TEXT, background: SURFACE_3, border: `0.5px solid ${HAIRLINE}` }}
                >
                  <span>📎</span>
                  <span className="max-w-[160px] truncate">{a.name}</span>
                  <span style={{ color: TEXT_3 }}>{formatBytes(a.size)}</span>
                  <button
                    data-testid="attachment-remove"
                    type="button"
                    title="Remove"
                    onClick={() => setAttachments(prev => prev.filter(x => x.id !== a.id))}
                    className="transition-colors"
                    style={{ color: TEXT_3 }}
                  >✕</button>
                </span>
              ))}
              {attachError && (
                <span data-testid="attachment-error" className="text-[10px]" style={{ color: RED }}>{attachError}</span>
              )}
            </div>
          )}
          {attachments.some(a => a.truncated) && (
            <p data-testid="attachment-warning" className="text-[10px]" style={{ color: "#f5a524" }}>
              A long file is attached: only its first 12,000 characters will be used.
            </p>
          )}
          <form onSubmit={(e) => { e.preventDefault(); handleChatSend(chatInput, attachments); }} className="relative">
            <input
              ref={fileInputRef}
              data-testid="chat-file"
              type="file"
              multiple
              accept={ACCEPT_ATTR}
              className="hidden"
              onChange={(e) => {
                const picked = Array.from(e.target.files ?? []);
                e.target.value = "";
                void handleAttachFiles(picked);
              }}
            />
            <button
              type="button"
              data-testid="chat-attach"
              title="Attach a PDF, Word file, text file or image"
              disabled={chatStreaming || attachBusy}
              onClick={() => fileInputRef.current?.click()}
              className="absolute left-2 top-1/2 -translate-y-1/2 w-7 h-7 flex items-center justify-center rounded-full transition-colors disabled:opacity-30"
              style={{ color: TEXT_2 }}
            >
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
                <path d="M21.44 11.05l-9.19 9.19a6 6 0 0 1-8.49-8.49l9.19-9.19a4 4 0 0 1 5.66 5.66l-9.2 9.19a2 2 0 0 1-2.83-2.83l8.49-8.48" />
              </svg>
            </button>
            <input
              type="text" value={chatInput}
              onChange={(e) => setChatInput(e.target.value)}
              placeholder="Ask CloakIQ anything..."
              disabled={chatStreaming}
              className={`${inputClass} pl-10`}
              style={inputStyle}
            />
            <button type="submit" disabled={chatStreaming || (!chatInput.trim() && !attachments.length)}
              title="Send"
              className="absolute right-1.5 top-1/2 -translate-y-1/2 w-8 h-8 flex items-center justify-center rounded-full transition-colors disabled:opacity-30"
              style={chatInput.trim() || attachments.length ? { background: ACCENT, color: ON_ACCENT } : { color: TEXT_3 }}
            >
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
                <line x1="22" y1="2" x2="11" y2="13" /><polygon points="22 2 15 22 11 13 2 9 22 2" />
              </svg>
            </button>
          </form>
        </div>
      ) : (
        <form onSubmit={(e) => { e.preventDefault(); handleFollowUpSubmit(followUpText); }} className="relative">
          <input
            type="text" value={followUpText}
            onChange={(e) => setFollowUpText(e.target.value)}
            placeholder="Ask AI anything..."
            className={inputClass}
            style={inputStyle}
          />
          <button type="submit" disabled={!followUpText.trim()}
            title="Send"
            className="absolute right-1.5 top-1/2 -translate-y-1/2 w-8 h-8 flex items-center justify-center rounded-full transition-colors disabled:opacity-30"
            style={followUpText.trim() ? { background: ACCENT, color: ON_ACCENT } : { color: TEXT_3 }}
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
              <line x1="22" y1="2" x2="11" y2="13" /><polygon points="22 2 15 22 11 13 2 9 22 2" />
            </svg>
          </button>
        </form>
      )}
    </div>
  );

  return (
    <div
      className="h-screen w-full bg-transparent text-white flex flex-col pointer-events-none"
      style={{
        userSelect: "none",
        WebkitUserSelect: "none",
        fontFamily: "var(--font-sans)",
        WebkitAppRegion: "drag",
      } as React.CSSProperties}
    >
      {/* Everything except the logo collapses toward the top-left corner. `visibility`
          (not just opacity) is switched off once the fade finishes so nothing invisible
          can still catch the mouse. */}
      <motion.div
        className="flex-1 min-h-0 flex flex-col"
        initial={false}
        animate={collapsed ? { opacity: 0, scale: 0.9 } : { opacity: 1, scale: 1 }}
        transition={{ duration: 0.3, ease: [0.16, 1, 0.3, 1] }}
        onAnimationComplete={() => { if (collapsed) setFullyHidden(true); }}
        style={{ transformOrigin: "28px 28px", visibility: fullyHidden ? "hidden" : "visible" }}
      >
        {/* ── The overlay ── */}
        <div
            data-testid="overlay-window"
            className="relative flex-1 min-h-0 m-2 flex flex-col rounded-[20px] overflow-hidden pointer-events-auto"
            // Fully opaque. backdrop-filter can't blur whatever real window sits
            // behind this transparent Electron overlay, and even a 0.94 alpha
            // still let that window's text ghost through the card, so there's no
            // transparency here at all (and no blur — it has nothing to blur).
            //
            // `no-drag`: the window's root is a drag region, and a drag region is
            // inherited by everything inside it that does not say otherwise. A
            // click on a drag region moves the window instead of reaching the
            // button, so everything interactive in the card — Settings included —
            // has to be outside it. The title strip below is the drag region.
            style={{ background: WINDOW_BG, border: `0.5px solid ${HAIRLINE}`, WebkitAppRegion: "no-drag" } as React.CSSProperties}
          >
            {/* ── Title strip: the brand, and the drag region for the window ── */}
            <div
              className="flex-none flex items-center gap-2 px-3 h-7"
              style={{ WebkitAppRegion: "drag" } as React.CSSProperties}
            >
              <button
                onClick={handleMinimize}
                title="Minimize — collapse to the logo (click the logo to reopen)"
                aria-label="Minimize CloakIQ"
                className="flex items-center gap-1.5 rounded-full pr-2 outline-none transition-opacity hover:opacity-100 opacity-80"
                style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}
              >
                <CloakLogo size={16} variant="calm" alt="" />
                <span className="text-[11px] font-semibold tracking-tight" style={{ color: TEXT_2 }}>CloakIQ</span>
              </button>
            </div>

            {/* ── Settings ── the same panel as the home screen (API keys with
                 Active/Off, shortcuts, opacity, audio test). It takes the place
                 of the transcript and answer panels; the bottom bar stays, so
                 the call can still be ended from here. */}
            {settingsOpen && (
              <div className="relative flex-1 min-h-0">
                <HomeSettingsPanel contained onClose={() => setSettingsOpen(false)} />
              </div>
            )}

            {/* ── Transcript + answer ── */}
            {!settingsOpen && (
            <div className="flex-1 min-h-0 flex flex-col min-[900px]:flex-row">
              {transcriptVisible && (
                <TranscriptPanel
                  segments={audio.transcript}
                  partial={audio.livePartial}
                  isLiveActive={liveActive}
                  reconnecting={audio.reconnecting}
                  language={(settings.transcriptionEngine === "tinyasr" ? settings.tinyasrLanguage : settings.deepgramLanguage) ?? ""}
                  mode={sessionMode(interviewSession)}
                  layout={transcriptLayout}
                  onSend={() => { void handleManualSend(); }}
                  canSend={liveActive && !!audio.liveText.trim()}
                />
              )}
              <AnswerPanel
                activeTab={activeTab}
                page={activePage}
                pageIndex={safePageIndex}
                totalPages={totalPages}
                onPrev={() => setPageIndex(p => Math.max(0, p - 1))}
                onNext={() => setPageIndex(p => Math.min(Math.max(0, totalPages - 1), p + 1))}
                newerCount={newerCount}
                onNewest={handleNextQuestion}
                onClearSession={() => finishSession(false)}
                onOpenPicker={() => setPickerOpen(true)}
                overlay={
                  <AnswerPicker
                    open={pickerOpen}
                    items={pickerItems}
                    activeId={activePage?.id ?? null}
                    onClose={() => setPickerOpen(false)}
                    onJump={(id) => {
                      const idx = pages.findIndex(p => p.id === id);
                      if (idx >= 0) setPageIndex(idx);
                    }}
                    onToggleMark={toggleMark}
                  />
                }
                isLiveActive={liveActive}
                status={answerStatus}
                mode={sessionMode(interviewSession)}
                fontSize={answerFontSize}
                onFontSizeChange={(size) => {
                  // The size chosen here is the same setting as in Settings.
                  updateSettings({ answerFontSize: size });
                  window.cloakiq.saveSettings(useStore.getState().settings);
                }}
                sectioned={sectioned}
                onVote={(vote) => { if (activePage) setVote(activePage.id, vote); }}
                statusWarning={audio.statusWarning}
                engineMissing={!audio.isModelReady}
                downloadProgress={audio.downloadProgress}
                onOpenSettings={() => setSettingsOpen(true)}
                chat={chatPanel}
                onClearChat={() => setChatMessages([])}
                footer={panelFooter}
                bodyRef={bodyRef}
              />
            </div>
            )}

            <BottomBar
              isLiveActive={liveActive}
              onToggleLive={handleToggleLive}
              onScreenAnalysis={() => { handleTabChange("screen"); void handleScreenAnalysis(); }}
              activeTab={activeTab}
              onTabChange={handleTabChange}
              onStop={() => finishSession(true)}
              onOpenSettings={() => setSettingsOpen((v) => !v)}
              onMinimize={handleMinimize}
              liveState={isStreaming ? "answering" : pendingId ? "forming" : "listening"}
              reconnecting={audio.reconnecting}
              timer={timer}
              autoAI={autoAI}
              onToggleAutoAI={() => setAutoAI(v => !v)}
              opacity={settings.opacity ?? 1}
              onOpacityChange={handleOpacity}
              language={(settings.transcriptionEngine === "tinyasr" ? settings.tinyasrLanguage : settings.deepgramLanguage) ?? ""}
              onLanguageChange={(code) => {
                // The hook reopens the stream with the new language; the
                // choice is saved so the next session starts with it. The
                // two engines keep separate language codes.
                if (useStore.getState().settings.transcriptionEngine === "tinyasr") {
                  updateSettings({ tinyasrLanguage: code });
                } else {
                  updateSettings({ deepgramLanguage: code });
                }
                window.cloakiq.saveSettings(useStore.getState().settings);
              }}
              mode={sessionMode(interviewSession)}
              transcriptVisible={transcriptVisible}
              transcriptAvailable={transcriptAvailable}
              onToggleTranscript={() => setTranscriptOpen((v) => !v)}
            />

            {/* ── Resize handles ── the window is frameless, so these are the
                only edges the mouse can grab. */}
            <ResizeHandle dir="e" onSize={setResizeSize} />
            <ResizeHandle dir="s" onSize={setResizeSize} />
            <ResizeHandle dir="se" onSize={setResizeSize} />
        </div>
      </motion.div>

      {/* ── Minimized: just the logo, in the spot the title strip's brand was ── */}
      <AnimatePresence>
        {collapsed && <MinimizedLogo key="minimized-logo" onExpand={handleExpand} live={liveActive} busy={isStreaming} />}
      </AnimatePresence>

      {/* ── Size readout while a resize handle is held ── */}
      {resizeSize && (
        <div
          className="absolute bottom-5 left-1/2 -translate-x-1/2 px-3 py-1.5 rounded-full pointer-events-none"
          style={{ background: "#000", border: `0.5px solid ${HAIRLINE}` }}
        >
          <span className="text-[11px] tabular-nums" style={{ color: TEXT, fontFamily: "var(--font-mono)" }}>{resizeSize.width} × {resizeSize.height}</span>
        </div>
      )}

      {/* ── Provider Fallback Notice — visible, unlike the old silent Groq
          fallback bug this deliberately avoids repeating ── */}
      <AnimatePresence>
        {fallbackNotice && !error && (
          <motion.div initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }}
            className="absolute bottom-16 left-1/2 -translate-x-1/2 px-4 py-2 rounded-full pointer-events-auto"
            style={{ background: "#18181b", border: `0.5px solid ${HAIRLINE}`, WebkitAppRegion: "no-drag" } as React.CSSProperties}>
            <p className="text-[12px] flex gap-2 items-center" style={{ color: TEXT }}>
              {fallbackNotice}
              <button onClick={() => setFallbackNotice(null)} className="ml-2 transition-colors" style={{ color: TEXT_3 }}>✕</button>
            </p>
          </motion.div>
        )}
      </AnimatePresence>

      {/* ── Error Banner ── */}
      <AnimatePresence>
        {error && (
          <motion.div initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }}
            className="absolute bottom-16 left-1/2 -translate-x-1/2 px-4 py-2 rounded-[16px] pointer-events-auto"
            style={{ background: "#18181b", border: `0.5px solid ${RED_BORDER}`, WebkitAppRegion: "no-drag" } as React.CSSProperties}>
            <p className="text-[12px] flex gap-2 items-start whitespace-pre-line" style={{ color: "#fecaca" }}>
              <span>⚠️</span> {error}
              <button onClick={() => setError(null)} className="ml-2 transition-colors" style={{ color: "#fca5a5" }}>✕</button>
            </p>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
};
