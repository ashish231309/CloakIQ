import React, { useEffect, useState, useCallback, useRef, useMemo } from "react";
import { motion, AnimatePresence } from "framer-motion";
import { useStore } from "../store/useStore";
import { streamWithFallback, warmProviderConnection, type ProviderName } from "../lib/ai";
import { activeProviderKey, isProviderDisabled, usableApiKeys } from "../lib/providerState";
import { buildPrompt, buildSessionContext, buildLiveInterviewPrompt, buildChatPrompt, buildFollowUpPrompt } from "../lib/prompts";
import { v4 as uuidv4 } from "uuid";
import { TopBar, type InterviewTab } from "../components/TopBar";
import { HomeSettingsPanel } from "../components/HomeSettingsPanel";
import { MinimizedLogo } from "../components/MinimizedLogo";
import { useMinimizedClickThrough } from "../hooks/useMinimizedClickThrough";
import { SolutionCard } from "../components/SolutionCard";
import { useInterviewAudio } from "../hooks/useInterviewAudio";
import { compressScreenshot } from "../lib/utils/imageCompressor";
import GhostMascot from "../components/ghost/GhostMascot";

const BASE = "#1b1b26";
const nm = (raised = true) =>
  raised
    ? "6px 6px 14px rgba(0,0,0,0.55), -3px -3px 8px rgba(255,255,255,0.04)"
    : "inset 4px 4px 10px rgba(0,0,0,0.5), inset -2px -2px 6px rgba(255,255,255,0.04)";

const NavButton: React.FC<{ onClick: () => void; disabled?: boolean; children: React.ReactNode; title?: string }> = ({ onClick, disabled = false, children, title }) => {
  const [hovered, setHovered] = useState(false);
  return (
    <button
      onClick={onClick}
      disabled={disabled}
      title={title}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      className="w-7 h-7 flex items-center justify-center rounded-lg transition-all text-sm font-bold select-none outline-none"
      style={{
        background: BASE,
        boxShadow: disabled ? "none" : hovered ? nm(false) : nm(true),
        color: disabled ? "rgba(255,255,255,0.15)" : "rgba(255,255,255,0.5)",
      }}
    >
      {children}
    </button>
  );
};

const CopyButton: React.FC<{ text: string }> = ({ text }) => {
  const [copied, setCopied] = useState(false);
  return (
    <button
      onClick={async () => {
        try { await navigator.clipboard.writeText(text); setCopied(true); setTimeout(() => setCopied(false), 2000); } catch {}
      }}
      className="flex items-center gap-1 px-2 py-0.5 rounded-md text-[9px] font-bold transition-all"
      style={copied
        ? { background: "rgba(34,197,94,0.12)", color: "#4ade80", border: "1px solid rgba(34,197,94,0.25)" }
        : { background: "rgba(255,255,255,0.04)", color: "rgba(255,255,255,0.3)", border: "1px solid rgba(255,255,255,0.07)" }
      }
    >
      {copied ? "✓ Copied" : "Copy"}
    </button>
  );
};

export const Home: React.FC = () => {
  const {
    currentSolution, isStreaming, screenshots, error, settings,
    sessionMessages, addScreenshot, setCurrentSolution, appendToSolution,
    setIsStreaming, setError, clearSolution, clearScreenshots, addToHistory, addSessionMessage, updateSettings, interviewSession,
  } = useStore();

  const [settingsOpen, setSettingsOpen] = useState(false);
  // Minimized = the whole overlay collapsed to just the logo. Everything stays mounted
  // (live audio, streaming answers and the session keep running); it is only hidden.
  const [collapsed, setCollapsed] = useState(false);
  const [fullyHidden, setFullyHidden] = useState(false);
  const handleMinimize = useCallback(() => setCollapsed(true), []);
  useMinimizedClickThrough(collapsed);
  const handleExpand = useCallback(() => {
    setFullyHidden(false);
    setCollapsed(false);
    window.ghostly.enableMouse();
  }, []);
  const [followUpText, setFollowUpText] = useState("");
  const [followUpFocused, setFollowUpFocused] = useState(false);
  const [chatFocused, setChatFocused] = useState(false);
  const [activeTab, setActiveTab] = useState<InterviewTab>("ai");
  const [liveActive, setLiveActive] = useState(false);
  // Fix: load autoAI from saved settings instead of hardcoded true
  const [autoAI, setAutoAI] = useState(() => settings.autoAI ?? true);
  const [qaPages, setQaPages] = useState<{ question: string; answer: string }[]>([]);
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
  const sessionQARef      = useRef<{ question: string; answer: string; feature: "ai-answer" | "screen" | "chat" | "follow-up"; timestamp: number }[]>([]);
  const [pageIndex, setPageIndex] = useState(0);
  const [userNavigated, setUserNavigated] = useState(false); // user manually changed page
  const [pendingTranscript, setPendingTranscript] = useState("");
  // Chat state
  const [chatMessages, setChatMessages] = useState<{ role: "user" | "assistant"; text: string }[]>([]);
  const [chatInput, setChatInput] = useState("");
  const [chatStreaming, setChatStreaming] = useState(false);
  const chatEndRef = useRef<HTMLDivElement>(null);

  const audio = useInterviewAudio();

  const screenshotsRef = useRef<string[]>(screenshots);
  const abortControllerRef = useRef<AbortController | null>(null);
  const answerEndRef = useRef<HTMLDivElement>(null);

  useEffect(() => { screenshotsRef.current = screenshots; }, [screenshots]);
  useEffect(() => () => { abortControllerRef.current?.abort(); }, []);

  // Auto scroll answer
  useEffect(() => {
    answerEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [currentSolution]);

  // Auto scroll chat
  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [chatMessages, chatStreaming]);

  // Keep the answering provider's connection warm for the whole interview, so the
  // first Screen/AI answer doesn't spend its first ~0.2s+ on DNS/TCP/TLS. Idle
  // connections get dropped after a few minutes, hence the periodic refresh.
  useEffect(() => {
    const name = settings.activeProvider as ProviderName;
    warmProviderConnection(name);
    const t = window.setInterval(() => warmProviderConnection(name), 4 * 60 * 1000);
    return () => window.clearInterval(t);
  }, [settings.activeProvider]);

  // ── Core AI Stream ──────────────────────────────────────────────────────────
  const runAIStream = useCallback(async (
    screenshotList: string[],
    transcriptOverride?: string,
    followUpQuery?: string,
  ) => {
    const providerName = settings.activeProvider;
    const activeKey = activeProviderKey(settings);

    if (!activeKey) {
      setError(
        isProviderDisabled(settings, providerName)
          ? `${providerName} is deactivated. Open Settings → API Keys and activate a provider.`
          : `No API key for ${providerName}. Open Settings to add one.`
      );
      setIsStreaming(false);
      return;
    }

    const isFollowUp = !!followUpQuery;
    if (!screenshotList.length && !transcriptOverride && !isFollowUp && !sessionMessages.length) {
      setError("No screenshots yet. Press Ctrl+E to capture screen first.");
      setIsStreaming(false);
      return;
    }

    abortControllerRef.current?.abort();
    const ctrl = new AbortController();
    abortControllerRef.current = ctrl;
    const signal = ctrl.signal;

    setCurrentSolution("");
    setError(null);
    setIsStreaming(true);
    setFollowUpText("");

    let prompt = "";
    // Screen analysis (and any other caller that hands runAIStream a fully-built
    // prompt via followUpQuery) is detected here once, and reused below for the
    // saved questionText too — previously questionText had its own, narrower
    // "staff engineer" -only check, so every screen-analysis answer for any
    // interviewType other than system_design stored/displayed the entire raw
    // prompt ("You are an expert python developer...") as if it were the
    // interviewer's question.
    const isFormattedPrompt = !!followUpQuery && (
      followUpQuery.includes("## Approach") ||
      followUpQuery.includes("You are an expert") ||
      followUpQuery.includes("staff engineer")
    );
    if (followUpQuery) {
      if (isFormattedPrompt) {
        prompt = followUpQuery; // Already built prompt — directly use karo
      } else {
        prompt = buildFollowUpPrompt(followUpQuery, interviewSession);
      }
    } else if (transcriptOverride) {
        prompt = buildLiveInterviewPrompt(transcriptOverride, interviewSession);
    } else {
      prompt = buildPrompt(interviewSession);
    }

    try {
      let fullSolution = "";
      const latestScreenshot = transcriptOverride ? undefined :
        screenshotList.length > 0 ? screenshotList[screenshotList.length - 1] : undefined;
      const historyContext = sessionMessages.slice(-4).map((m) => ({ role: m.role, content: m.content }));

      const stream = streamWithFallback(
        providerName as ProviderName,
        {
          base64Image: latestScreenshot, prompt, messages: historyContext,
          model: settings.activeModel,
          apiKey: activeKey,
          mimeType: latestScreenshot?.includes("image/jpeg") ? "image/jpeg" : "image/png",
          maxTokens: transcriptOverride ? 2048 : 4096,
          // Previously this AbortController only got checked between chunks
          // inside the loop below (`if (signal.aborted) break`) — it never
          // actually reached the network call, so a request that simply never
          // received a response (not aborted, just stalled) would hang the
          // await forever. Composed with a 60s hard timeout — generous enough
          // that a normal (even slow) streaming answer won't hit it — so a
          // genuinely stalled connection eventually fails instead of hanging.
          signal: AbortSignal.any([signal, AbortSignal.timeout(60000)]),
        },
        usableApiKeys(settings),
        settings.autoSwitchProvider ?? true,
        ({ from, to, reason }) => setFallbackNotice(
          reason === "vision"
            ? `👁️ ${from} can't see screenshots — this answer used ${to} instead.`
            : `⚡ ${from} hit a rate limit — this answer used ${to} instead.`
        ),
      );

      let lastFlush = Date.now();
      let pendingBuffer = "";

      for await (const chunk of stream) {
        if (signal.aborted) break;
        fullSolution += chunk;
        pendingBuffer += chunk;

        const now = Date.now();
        if (now - lastFlush > 50) {
          appendToSolution(pendingBuffer);
          pendingBuffer = "";
          lastFlush = now;
        }
      }

      if (pendingBuffer && !signal.aborted) {
        appendToSolution(pendingBuffer);
        pendingBuffer = "";
      }

      if (signal.aborted) return;

      // Track feature used
      if (transcriptOverride) featuresUsedRef.current.add("ai-answer");
      else if (screenshotList.length) featuresUsedRef.current.add("screen");

      // Save Q&A to session history
      const questionText = transcriptOverride || (followUpQuery && !isFormattedPrompt ? followUpQuery : "Screen Analysis");
      const featureTag = transcriptOverride ? "ai-answer" : screenshotList.length ? "screen" : "follow-up";
      sessionQARef.current.push({ question: questionText, answer: fullSolution, feature: featureTag, timestamp: Date.now() });

      // Commit answer to QA page
      if (transcriptOverride) {
        setQaPages(prev => {
          const last = prev[prev.length - 1];
          if (last && last.question === transcriptOverride && !last.answer)
            return [...prev.slice(0, -1), { ...last, answer: fullSolution }];
          return prev;
        });
      }

      addSessionMessage({ id: uuidv4(), role: "user", content: questionText, screenshotBase64: latestScreenshot });
      addSessionMessage({ id: uuidv4(), role: "assistant", content: fullSolution });

      // Clear the streaming buffer + used screenshots on completion, WITHOUT wiping
      // sessionMessages — that history is exactly what powers Q1/Q2/Q3 pagination for
      // Screen Analysis and AI-answer follow-ups. This used to call clearSolution(),
      // which also resets sessionMessages to [] — deleting the answer just added to
      // history (lines above) a moment after adding it, which is why a completed
      // Screen Analysis answer would flash on screen and then vanish entirely.
      if (!liveActive) {
        setCurrentSolution("");
        clearScreenshots();
      }

    } catch (err) {
      if (signal.aborted) return;
      setError(err instanceof Error ? err.message : "AI streaming failed");
    } finally {
      if (!signal.aborted) { setIsStreaming(false); }
    }
  }, [settings, sessionMessages, interviewSession, setCurrentSolution, setError, setIsStreaming, appendToSolution, addToHistory, addSessionMessage, liveActive, clearScreenshots, setFallbackNotice]);

  // ── Auto AI: silence detection — 2.5s after last transcript change ──────────
  const silenceTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const lastLiveTextRef = useRef("");
  // Fix: stable ref to avoid stale closure inside setTimeout
  const runAIStreamRef = useRef(runAIStream);
  useEffect(() => { runAIStreamRef.current = runAIStream; }, [runAIStream]);

  // Read inside the setTimeout below instead of the closed-over `liveActive` —
  // React's effect-cleanup (which clears silenceTimerRef) is a passive effect,
  // not guaranteed to run before an already-scheduled timer fires. If the user
  // switches to Screen/Chat (or clicks Stop) in the ~1 second right before a
  // pending silence timer was due, the stale timer could still fire an extra
  // live AI-answer request after the tab switch — racing the Screen Analysis
  // request that just started and burning through the AI provider's quota for
  // no visible reason (reported as "screen capture fails + false daily limit").
  const liveActiveRef = useRef(liveActive);
  useEffect(() => { liveActiveRef.current = liveActive; }, [liveActive]);

  useEffect(() => {
    if (!liveActive || !autoAI || isStreaming) return;
    const text = audio.liveText.trim();
    if (!text || text === lastLiveTextRef.current) return;
    lastLiveTextRef.current = text;

    if (silenceTimerRef.current) clearTimeout(silenceTimerRef.current);
    const endsWithQuestion = text.endsWith("?") || text.includes("?");
    const silenceDelay = endsWithQuestion ? 800 : 2200;

    silenceTimerRef.current = setTimeout(() => {
      if (!liveActiveRef.current) return;
      const current = audio.liveText.trim();
      if (!current || isStreaming) return;

      // Filter out short filler interjections (< 4 words unless ends with ?)
      const words = current.split(/\s+/).filter(Boolean);
      const isShortFiller = words.length < 4 && !current.endsWith("?");
      if (isShortFiller) return;

      // Auto-save previous Q&A into QA History Pages before starting new question
      if (pendingTranscript && currentSolution) {
        setQaPages(prev => [...prev, { question: pendingTranscript, answer: currentSolution }]);
        setPageIndex(prev => prev + 1);
      }

      audio.clearLiveText();
      setPendingTranscript(current);
      runAIStreamRef.current([], current);
    }, silenceDelay);

    return () => { if (silenceTimerRef.current) clearTimeout(silenceTimerRef.current); };
  }, [audio.liveText, liveActive, autoAI, isStreaming, pendingTranscript, currentSolution]);

  // ── Toggle Live Mode (AI Answer tab click) ──────────────────────────────────
  const handleToggleLive = useCallback(async () => {
    if (liveActive) {
      audio.stopInterview();
      setLiveActive(false);
      setPendingTranscript("");
      return;
    }
    if (!audio.isModelReady) {
      setError(audio.downloadProgress !== null
        ? `Transcription engine downloading (${audio.downloadProgress}%). Please wait...`
        : "Deepgram API key missing — add it in Api Setup.");
      return;
    }
    // Reset session tracking when starting fresh
    sessionStartRef.current = Date.now();
    featuresUsedRef.current = new Set();
    sessionQARef.current = [];
    clearSolution();
    setQaPages([]);
    setPageIndex(0);
    setPendingTranscript("");
    setLiveActive(true);
    // Used to fire-and-forget this — if capture genuinely failed to start
    // (getDisplayMedia rejected, zero audio tracks), liveActive stayed stuck
    // true with nothing telling the UI, so "Listening…" pulsed forever with
    // no error and no way to tell it apart from real silence.
    const started = await audio.startInterview();
    if (!started) {
      setLiveActive(false);
      setError("Couldn't start listening — check Windows Sound Settings for a working default playback device, then try again.");
    }
  }, [liveActive, audio, clearSolution, setError]);

  // ── Manual Send — liveText AI ko bhejo, same screen pe answer dikhe ─────────
  const handleManualSend = useCallback(() => {
    const t = audio.liveText.trim();
    if (!t) return;
    audio.clearLiveText();
    setPendingTranscript(t);
    runAIStream([], t);
  }, [audio, runAIStream]);

  // ── Next Question — current Q&A save, screen clear ────────────────────────
  const handleNextQuestion = useCallback(() => {
    if (pendingTranscript && currentSolution) {
      setQaPages(prev => [...prev, { question: pendingTranscript, answer: currentSolution }]);
      setPageIndex(prev => prev + 1);
    }
    setPendingTranscript("");
    clearSolution();
    audio.clearLiveText();
  }, [pendingTranscript, currentSolution, clearSolution, audio]);

  // ── Screen Analysis ─────────────────────────────────────────────────────────
  const handleScreenAnalysis = useCallback(async () => {
    try {
      // Abort any ongoing AI stream first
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
      // Reset just the streaming buffer + screenshots for the NEW capture — not
      // sessionMessages, which would erase every previous screen-analysis page
      // (Q1, Q2...) each time a fresh screenshot is taken.
      setCurrentSolution("");
      clearScreenshots();
      setError(null);
      const rawB64 = await window.ghostly.captureFullscreen();
      const compressedB64 = await compressScreenshot(rawB64);
      addScreenshot(compressedB64);
      // interviewSession carries the candidate's custom instructions / job
      // description / profile — this used to be omitted here, so Screen
      // Analysis silently ignored any custom instructions the user set in
      // Interview Setup (only the live "AI Answer" path included them).
      const screenPrompt = buildPrompt(interviewSession);
      runAIStream([compressedB64], undefined, screenPrompt);
    } catch { setError("Failed to capture screen."); }
  }, [runAIStream, setError, addScreenshot, liveActive, audio, setCurrentSolution, clearScreenshots, setIsStreaming, interviewSession]);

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
      setLiveActive(false);
    }

    setActiveTab(tab);
    // Note: TopBar's handleTabClick already calls onScreenAnalysis() directly when
    // the Screen tab is clicked (same pattern as "ai" calling onToggleLive()) — this
    // function used to ALSO trigger handleScreenAnalysis() here, so every single
    // click fired two full capture+AI cycles back to back, racing each other and
    // causing the just-shown answer to get wiped and replaced mid-flight.
  }, [liveActive, audio, setIsStreaming]);

  // ── Normal mode QA pairs — Fix #17: only recalc when streaming done, not every chunk
  const sessionMessagesForPairs = isStreaming ? undefined : sessionMessages;
  const normalQaPairs = useMemo(() => {
    const src = sessionMessagesForPairs ?? sessionMessages;
    const pairs: { user: any; assistant: any }[] = [];
    let cur: any = null;
    src.forEach((msg) => {
      if (msg.role === "user") { if (cur) pairs.push(cur); cur = { user: msg, assistant: null }; }
      else if (msg.role === "assistant" && cur) { cur.assistant = msg; pairs.push(cur); cur = null; }
    });
    if (cur) pairs.push(cur);
    return pairs;
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionMessagesForPairs]);

  // ── Page navigation ─────────────────────────────────────────────────────────
  // In live mode: qaPages. In normal mode: normalQaPairs
  const pages = liveActive ? qaPages : normalQaPairs.map(p => ({
    question: p.user?.content || "",
    answer: p.assistant?.content || "",
  }));

  const livePageIndex = pages.length;
  // "screen" used to be hard-capped at a single page (always showing pages[0], the
  // very first screen analysis ever taken) instead of accumulating Q1/Q2/Q3 pages
  // the same way AI Answer already does. That special-casing was originally papering
  // over a different bug — sessionMessages (which normalQaPairs is built from) was
  // being wiped on every screen-analysis completion, so pages was always empty for
  // this tab anyway. Now that history persists correctly, Screen uses the exact same
  // pagination as any other non-live tab.
  const totalPages = liveActive
    ? pages.length + (audio.liveText || pendingTranscript || isStreaming || currentSolution ? 1 : 0)
    : Math.max(1, pages.length + (isStreaming ? 1 : 0));

  const isOnLivePage = pageIndex >= pages.length;
  // Fix: clamp pageIndex to prevent out-of-bounds blank screen
  const safePageIndex = Math.min(pageIndex, Math.max(0, pages.length - 1));
  const activePage = !isOnLivePage ? (pages[safePageIndex] ?? null) : null;

  // In live mode: current screen = pendingTranscript + currentSolution (same screen)
  const liveQuestion = pendingTranscript || audio.liveText;
  const liveAnswer = currentSolution;

  // Auto jump to live page when new question arrives — only if user hasn't manually navigated.
  // This only watched qaPages.length before, so a new Screen Analysis or AI-answer
  // follow-up page (built from normalQaPairs/sessionMessages, not qaPages) never
  // triggered the auto-jump — pageIndex would silently go stale after each new page.
  useEffect(() => {
    if (!userNavigated) setPageIndex(livePageIndex);
  }, [pages.length, livePageIndex]);

  useEffect(() => {
    if (normalQaPairs.length > 0 && !isStreaming && !liveActive)
      setPageIndex(normalQaPairs.length - 1);
  }, [normalQaPairs.length, isStreaming, liveActive]);

  // Reset userNavigated when a new answer starts streaming
  useEffect(() => {
    if (isStreaming) setUserNavigated(false);
  }, [isStreaming]);

  // Bare Left/Right arrow Q-navigation — only fires while the overlay window has
  // keyboard focus (unlike Ctrl+8/Ctrl+2 below, which work from anywhere via a
  // global shortcut). This used to be registered a second time further down in
  // this component with near-identical logic, which made every arrow press
  // double-fire (advancing/rewinding two pages instead of one) — this is now the
  // only registration.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return;
      if (e.key === "ArrowLeft") { setUserNavigated(true); setPageIndex(p => Math.max(0, p - 1)); }
      // Fix: guard against totalPages=0 to avoid -1 index
      if (e.key === "ArrowRight") { setUserNavigated(true); setPageIndex(p => Math.min(Math.max(0, totalPages - 1), p + 1)); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [totalPages]);

  const handleFollowUpSubmit = useCallback((text: string) => {
    if (!text.trim() || isStreaming) return;
    runAIStream([], undefined, text.trim());
  }, [isStreaming, runAIStream]);

  const saveSessionToHistory = useCallback(async () => {
    const qaList = sessionQARef.current;
    if (!qaList.length) return;
    const duration = Math.round((Date.now() - sessionStartRef.current) / 1000);
    // Determine interviewType: if any ai-answer feature used, mark as live-interview
    const hasLive = featuresUsedRef.current.has("ai-answer");
    const sessionEntry = {
      id: uuidv4(),
      timestamp: sessionStartRef.current,
      solution: qaList[0]?.answer || "",
      provider: settings.activeProvider,
      model: settings.activeModel,
      interviewType: hasLive ? "live-interview" : "general",
      companyName: interviewSession?.companyName || "",
      position: interviewSession?.position || "",
      durationSeconds: duration,
      featuresUsed: Array.from(featuresUsedRef.current) as ("ai-answer" | "screen" | "chat")[],
      qaHistory: qaList,
    };
    addToHistory(sessionEntry);
    try {
      const h = await window.ghostly.getHistory();
      // Deduplicate: remove any existing entry with same session start timestamp
      const filtered = h.filter((x: any) => x.timestamp !== sessionEntry.timestamp && x.id !== sessionEntry.id);
      await window.ghostly.saveHistory([sessionEntry, ...filtered]);
    } catch { /* best-effort */ }
    // Reset tracking for next session
    sessionStartRef.current = Date.now();
    featuresUsedRef.current = new Set();
    sessionQARef.current = [];
  }, [settings, interviewSession, addToHistory]);

  const handleRestart = useCallback(() => {
    abortControllerRef.current?.abort();
    // Fix: null out ref after abort to prevent double-abort
    abortControllerRef.current = null;
    if (silenceTimerRef.current) clearTimeout(silenceTimerRef.current);
    lastLiveTextRef.current = "";
    setIsStreaming(false);
    clearSolution();
    audio.stopInterview();
    setLiveActive(false);
    setQaPages([]);
    setPageIndex(0);
    setUserNavigated(false);
    setPendingTranscript("");
  // Fix: removed saveSessionToHistory from deps — it was causing stale closure
  }, [clearSolution, setIsStreaming, audio]);

  const goHome = useCallback(() => {
    useStore.getState().setAppScreen("home");
    setTimeout(() => window.ghostly.enableMouse(), 50);
    setTimeout(() => window.ghostly.enableMouse(), 300);
  }, []);

  const handleChatSend = useCallback(async (text: string) => {
    if (!text.trim() || chatStreaming) return;
    featuresUsedRef.current.add("chat");
    const userMsg = { role: "user" as const, text: text.trim() };
    setChatMessages(prev => [...prev, userMsg]);
    setChatInput("");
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

    try {
      const history = chatMessages.slice(-8).map(m => ({ role: m.role, content: m.text }));
      const stream = streamWithFallback(
        settings.activeProvider as ProviderName,
        {
          prompt: buildChatPrompt(text.trim(), interviewSession), messages: history, model: settings.activeModel, apiKey: activeKey, maxTokens: 2048,
          // Same "stalled connection hangs the chat input forever" gap as the
          // main AI-answer path — chat has no cancel button, so this timeout
          // is its only way out of a dead request.
          signal: AbortSignal.timeout(60000),
        },
        usableApiKeys(settings),
        settings.autoSwitchProvider ?? true,
        ({ from, to, reason }) => setFallbackNotice(
          reason === "vision"
            ? `👁️ ${from} can't see screenshots — this answer used ${to} instead.`
            : `⚡ ${from} hit a rate limit — this answer used ${to} instead.`
        ),
      );

      let full = "";
      let lastChatFlush = Date.now();
      setChatMessages(prev => [...prev, { role: "assistant", text: "" }]);
      for await (const chunk of stream) {
        full += chunk;
        const now = Date.now();
        if (now - lastChatFlush > 50) {
          const currentText = full;
          setChatMessages(prev => [
            ...prev.slice(0, -1),
            { role: "assistant", text: currentText },
          ]);
          lastChatFlush = now;
        }
      }
      setChatMessages(prev => [
        ...prev.slice(0, -1),
        { role: "assistant", text: full },
      ]);
      // Save chat Q&A to session history
      sessionQARef.current.push({ question: text.trim(), answer: full, feature: "chat", timestamp: Date.now() });
    } catch (err) {
      setChatMessages(prev => [...prev, { role: "assistant", text: `Error: ${err instanceof Error ? err.message : "AI failed"}` }]);
    } finally {
      setChatStreaming(false);
    }
  }, [chatStreaming, chatMessages, settings, setFallbackNotice, interviewSession]);

  // Force show window, opacity 1, and enable mouse on mount when entering interview screen
  useEffect(() => {
    window.ghostly.setOpacity(1);
    window.ghostly.show();
    window.ghostly.enableMouse();
  }, []);

  // After Ctrl+E/Ctrl+Enter show the answer, hotkeys.ts deliberately puts the
  // window into click-through mode so the meeting app underneath stays
  // clickable — but every interactive element's onMouseEnter calls
  // enableMouse() (full mouse capture) the moment the pointer enters it, and
  // nothing ever restored click-through afterward. A single window-level
  // listener here (rather than one per element) restores it once the pointer
  // actually leaves the overlay entirely. `relatedTarget === null` is the
  // standard way to distinguish "left the window" from "moved between
  // child elements" for a mouseout event.
  useEffect(() => {
    const onMouseOut = (e: MouseEvent) => {
      if (e.relatedTarget === null) window.ghostly.disableMouse();
    };
    window.addEventListener("mouseout", onMouseOut);
    return () => window.removeEventListener("mouseout", onMouseOut);
  }, []);

  // Hotkeys — all of these arrive as IPC events from Electron's system-wide
  // globalShortcut registrations (electron/hotkeys.ts), so they work regardless
  // of which window has OS focus (Zoom, the browser, your IDE). Renderer-side
  // `window.addEventListener('keydown', ...)` handlers used to be registered
  // here for Ctrl+N/Ctrl+0/Ctrl+E/Ctrl+8/Ctrl+2, which only fired while this
  // (usually invisible) overlay window itself happened to have keyboard focus —
  // effectively never during a real interview.
  useEffect(() => {
    // Ctrl+E / Ctrl+Shift+S / Ctrl+Shift+Enter (main process) both funnel through
    // here. Same compression as handleScreenAnalysis (imageCompressor defaults) so
    // both capture paths send an identical, text-legible payload (this used to be
    // sent uncompressed for the hotkey path only, several times larger).
    const offScreenshot = window.ghostly.onScreenshot(async (b64) => {
      const compressed = await compressScreenshot(b64);
      addScreenshot(compressed);
    });
    // Ctrl+Enter — solve whatever's already captured/transcribed. If it's a
    // screenshot-driven solve, use the same adaptive prompt handleScreenAnalysis
    // builds instead of an empty one.
    const offSolve = window.ghostly.onSolve(async () => {
      const followUp = screenshotsRef.current.length > 0
        ? buildPrompt(interviewSession)
        : undefined;
      await runAIStream(screenshotsRef.current, undefined, followUp);
    });
    const offStartOver = window.ghostly.onStartOver(handleRestart);

    // Ctrl+E capture failing (e.g. desktopCapturer erroring) used to only log
    // to the terminal — invisible in a packaged app, so it looked exactly
    // like the hotkey silently doing nothing.
    const offCaptureError = window.ghostly.onCaptureError((message) => setError(message));

    // Ctrl+N — Next Question (only meaningful while live-listening)
    const offNextQuestion = window.ghostly.onNextQuestion(() => {
      if (!liveActive) return;
      if (currentSolution && pendingTranscript) {
        setQaPages(prev => [...prev, { question: pendingTranscript, answer: currentSolution }]);
      }
      setPendingTranscript("");
      clearSolution();
      audio.clearLiveText();
      lastLiveTextRef.current = "";
      if (silenceTimerRef.current) clearTimeout(silenceTimerRef.current);
    });

    // Ctrl+0 — Manual Send (skip waiting for silence detection)
    const offManualSend = window.ghostly.onManualSend(() => {
      if (liveActive && audio.liveText.trim() && !isStreaming) {
        handleManualSend();
      }
    });

    // Ctrl+8 — Previous Question page
    const offPrevQuestion = window.ghostly.onPrevQuestion(() => {
      setUserNavigated(true);
      setPageIndex(p => Math.max(0, p - 1));
    });

    // Ctrl+2 — Next Question page
    const offNextQuestionPage = window.ghostly.onNextQuestionPage(() => {
      setUserNavigated(true);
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
  }, [runAIStream, addScreenshot, handleRestart, liveActive, isStreaming, currentSolution, pendingTranscript, handleManualSend, audio.liveText, totalPages, interviewSession]);

  const displayLiveText = audio.liveText || pendingTranscript;

  return (
    <div className="h-screen w-full bg-transparent text-white font-mono pointer-events-none flex flex-col" style={{ userSelect: "none", WebkitUserSelect: "none" } as React.CSSProperties}>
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
      {/* ── TopBar ── */}
      <div className="flex-none">
        <TopBar
          onOpenSettings={() => setSettingsOpen((v) => !v)}
          settingsOpen={settingsOpen}
          isLiveActive={liveActive}
          onToggleLive={handleToggleLive}
          onScreenAnalysis={handleScreenAnalysis}
          liveText={displayLiveText}
          onMicSend={handleManualSend}
          onNextQuestion={handleNextQuestion}
          showNext={liveActive && !isStreaming && !!currentSolution}
          activeTab={activeTab}
          onTabChange={handleTabChange}
          onStop={() => { saveSessionToHistory(); handleRestart(); useStore.getState().setAppScreen("home"); setTimeout(() => window.ghostly.enableMouse(), 50); setTimeout(() => window.ghostly.enableMouse(), 300); }}
          autoAI={autoAI}
          onToggleAutoAI={() => setAutoAI(v => !v)}
          onMinimize={handleMinimize}
        />
      </div>

      {/* ── Settings ── the same panel as the home screen (API keys with Active/Off,
           shortcuts, opacity, audio test). Not wrapped in AnimatePresence: it plays
           its own exit, and a parent-driven exit can hang behind its tab switcher.
           topInset keeps it clear of the top bar above. */}
      {settingsOpen && <HomeSettingsPanel onClose={() => setSettingsOpen(false)} topInset={56} />}

      {/* ── Main Content ── */}
      {!settingsOpen && (
        <div className="flex-1 min-h-0 flex justify-center px-3 pb-3 mt-1 pointer-events-auto overflow-hidden">
          <div className="w-full flex flex-col h-full">
            <div
              className="flex-1 min-h-0 flex flex-col rounded-2xl overflow-hidden"
              // Fully opaque. backdrop-filter can't blur whatever real window sits
              // behind this transparent Electron overlay, and even a 0.94 alpha
              // still let that window's text ghost through the card, so there's no
              // transparency here at all (and no blur — it has nothing to blur).
              style={{ background: "#0e0e12", border: "1px solid rgba(255,255,255,0.07)", boxShadow: "0 20px 50px rgba(0,0,0,0.45)" }}
              onMouseEnter={() => window.ghostly.enableMouse()}
            >
              {/* ── Card Header ── */}
              <div className="flex items-center justify-between px-4 h-11 flex-shrink-0"
                style={{ WebkitAppRegion: "drag", borderBottom: "1px solid rgba(255,255,255,0.06)" } as React.CSSProperties}>

                {activeTab === "chat" ? (
                  /* Chat header */
                  <>
                    <div className="flex items-center gap-2" style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}>
                      <span className="text-[11px] font-semibold text-white/50 font-sans">Chat</span>
                      {chatMessages.length > 0 && (
                        <button onClick={() => setChatMessages([])}
                          className="text-[10px] text-white/25 hover:text-red-400 transition-colors font-sans">Clear</button>
                      )}
                    </div>
                    <div style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties} />
                    <div className="flex items-center gap-2" style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}>
                      <div className="flex items-center gap-1.5">
                        <span className="text-[9px] text-white/25 uppercase tracking-wider">Opacity</span>
                        <input type="range" min="20" max="100"
                          value={Math.round((settings.opacity ?? 1) * 100)}
                          onChange={(e) => { const v = parseInt(e.target.value)/100; updateSettings({opacity:v}); window.ghostly.setOpacity(v); }}
                          className="w-14 h-1 accent-violet-400 cursor-pointer" />
                      </div>
                    </div>
                  </>
                ) : (
                <>
                  <div className="flex items-center gap-1.5" style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}>
                    <button onClick={() => { setUserNavigated(true); setPageIndex(p => Math.max(0, p - 1)); }}
                      disabled={pageIndex === 0 || totalPages === 0}
                      className="w-6 h-6 flex items-center justify-center rounded-lg hover:bg-white/10 text-white/30 hover:text-white/70 disabled:opacity-20 transition-colors text-sm">‹</button>
                    <span className="text-[11px] text-white/30 font-mono tabular-nums min-w-[40px] text-center">
                      {totalPages === 0 ? "—" : `${Math.min(pageIndex + 1, totalPages)} / ${totalPages}`}
                    </span>
                    <button onClick={() => { setUserNavigated(true); setPageIndex(p => Math.min(Math.max(0, totalPages - 1), p + 1)); }}
                      disabled={pageIndex >= totalPages - 1 || totalPages === 0}
                      className="w-6 h-6 flex items-center justify-center rounded-lg hover:bg-white/10 text-white/30 hover:text-white/70 disabled:opacity-20 transition-colors text-sm">›</button>
                  </div>

                  {/* Dots */}
                  {totalPages > 1 && (
                    <div className="flex gap-1.5 items-center" style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}>
                      {Array.from({ length: Math.min(totalPages, 10) }).map((_, i) => (
                        <button key={i} onClick={() => { setUserNavigated(true); setPageIndex(i); }}
                          className={`rounded-full transition-all ${
                            i === pageIndex ? "w-5 h-1.5 bg-violet-400" :
                            i === livePageIndex && liveActive ? "w-1.5 h-1.5 bg-green-400/70" :
                            "w-1.5 h-1.5 bg-white/20 hover:bg-white/40"
                          }`} />
                      ))}
                    </div>
                  )}

                  {/* Right controls */}
                  <div className="flex items-center gap-2" style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}>
                    <div className="flex items-center gap-1.5">
                      <span className="text-[9px] text-white/25 uppercase tracking-wider">Opacity</span>
                      <input type="range" min="20" max="100"
                        value={Math.round((settings.opacity ?? 1) * 100)}
                        onChange={(e) => {
                          const v = parseInt(e.target.value) / 100;
                          updateSettings({ opacity: v });
                          window.ghostly.setOpacity(v);
                        }}
                        className="w-14 h-1 accent-violet-400 cursor-pointer" />
                    </div>
                    <div className="w-px h-4 bg-white/10" />
                    <button onClick={handleRestart} title="Clear session"
                      className="w-7 h-7 flex items-center justify-center rounded-lg hover:bg-white/10 text-white/30 hover:text-white/70 transition-colors">
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5">
                        <path d="M21.5 2v6h-6M21.34 15.57a10 10 0 1 1-.59-9.21L21.5 8" />
                      </svg>
                    </button>
                  </div>
                </>
                )} {/* end chat/normal header */}
              </div>

              {/* ── Card Body ── */}
              <div className="flex-1 min-h-0 overflow-y-auto px-5 py-4">
                {activeTab === "chat" ? (

                  /* ── CHAT PANEL ── */
                  <div className="flex flex-col h-full">
                    {chatMessages.length === 0 ? (
                      <div className="flex-1 flex flex-col items-center justify-center gap-3 text-center">
                        <div className="text-4xl">💬</div>
                        <p className="text-[14px] font-semibold text-white/40 font-sans">Chat with Ghotly AI</p>
                        <p className="text-[12px] text-white/20 font-sans">Ask anything — coding, interview prep, explanations...</p>
                      </div>
                    ) : (
                      <div className="flex flex-col gap-4 pb-2">
                        {chatMessages.map((msg, i) => (
                          <div key={i} className={`flex flex-col gap-1.5 ${msg.role === "user" ? "items-end" : "items-start"}`}>
                            <span className={`text-[9px] font-bold uppercase tracking-widest ${
                              msg.role === "user" ? "text-violet-400/60" : "text-blue-400/60"
                            }`}>
                              {msg.role === "user" ? "You" : <span className="inline-flex items-center gap-1"><GhostMascot size={16} variant="calm" alt="" /> Ghotly AI</span>}
                            </span>
                            {msg.role === "user" ? (
                              <div className="max-w-[85%] bg-violet-500/15 border border-violet-500/20 rounded-2xl rounded-tr-sm px-4 py-2.5 text-[13px] text-white/85 font-sans leading-relaxed">
                                {msg.text}
                              </div>
                            ) : (
                              <div className="w-full rounded-xl overflow-hidden border border-white/[0.05]" style={{ background: "rgba(8,8,10,0.7)" }}>
                                <SolutionCard content={msg.text} isStreaming={chatStreaming && i === chatMessages.length - 1 && msg.text === ""} />
                              </div>
                            )}
                          </div>
                        ))}
                        {chatStreaming && chatMessages[chatMessages.length - 1]?.role === "assistant" && chatMessages[chatMessages.length - 1]?.text === "" && (
                          <div className="flex items-center gap-2 text-white/30 text-[12px] font-sans">
                            <span className="w-1.5 h-1.5 bg-violet-400 rounded-full animate-pulse" />
                            <span className="w-1.5 h-1.5 bg-violet-400 rounded-full animate-pulse" style={{ animationDelay: "0.2s" }} />
                            <span className="w-1.5 h-1.5 bg-violet-400 rounded-full animate-pulse" style={{ animationDelay: "0.4s" }} />
                          </div>
                        )}
                        <div ref={chatEndRef} />
                      </div>
                    )}
                  </div>
                ) : (
                <AnimatePresence mode="wait">
                  {totalPages === 0 && !isStreaming ? (
                    /* Empty state */
                    <motion.div key="empty" initial={{ opacity: 0 }} animate={{ opacity: 1 }}
                      className="h-full flex flex-col items-center justify-center gap-4 text-center py-8">
                      <GhostMascot size={84} variant="hello" alt="" />
                      <div>
                        <p className="text-[15px] font-semibold text-white/50 font-sans mb-2">Ghotly AI is ready</p>
                        <p className="text-[12px] text-white/25 font-sans leading-relaxed">
                          Click <span className="text-violet-400 font-semibold">AI Answer</span> to start live transcription<br />
                          or <span className="text-white/40 font-semibold">Analyze Screen</span> to capture & solve
                        </p>
                      </div>
                      {!audio.isModelReady && (
                        audio.downloadProgress !== null ? (
                          <div className="flex items-center gap-2 px-3 py-1.5 bg-blue-500/10 border border-blue-500/20 rounded-full mt-2">
                            <span className="w-1.5 h-1.5 bg-blue-400 rounded-full animate-pulse" />
                            <span className="text-[10px] text-blue-400/80">
                              {`Loading engine... ${audio.downloadProgress}%`}
                            </span>
                          </div>
                        ) : (
                          <button
                            onClick={() => setSettingsOpen(true)}
                            className="flex items-center gap-2 px-3 py-1.5 bg-amber-500/10 border border-amber-500/25 rounded-full mt-2 hover:bg-amber-500/15 transition-colors"
                          >
                            <span className="w-1.5 h-1.5 bg-amber-400 rounded-full" />
                            <span className="text-[10px] text-amber-400/90">Deepgram API key missing — open Settings</span>
                          </button>
                        )
                      )}
                    </motion.div>
                  ) : (
                    <motion.div key={pageIndex}
                      initial={{ opacity: 0, x: 6 }} animate={{ opacity: 1, x: 0 }}
                      exit={{ opacity: 0, x: -6 }} transition={{ duration: 0.1 }}
                      className="flex flex-col gap-5">

                      {/* ── Interviewer Question ── */}
                      {/* Hide question box for Screen Analysis — questionText is always
                          the literal "Screen Analysis" for any built-prompt answer now
                          (see isFormattedPrompt in runAIStream), so this one check covers
                          every interviewType, not just system_design. */}
                      {!(isOnLivePage && liveActive) &&
                        (isOnLivePage ? liveQuestion : activePage?.question) &&
                        activePage?.question !== "Screen Analysis" && (
                        <div>
                          <div className="flex items-center justify-between mb-2">
                            <div className="flex items-center gap-1.5">
                              <span className="text-[10px] font-bold text-yellow-400/60 uppercase tracking-widest">🎙️ Interviewer</span>
                              {!isOnLivePage && (
                                <span className="text-[9px] text-white/20 font-mono">Q{pageIndex + 1}</span>
                              )}
                            </div>
                            <CopyButton text={isOnLivePage ? liveQuestion : activePage?.question || ""} />
                          </div>
                          <div className="text-[13px] text-white/80 leading-relaxed font-sans bg-white/[0.03] rounded-xl px-4 py-3 border border-white/[0.05]">
                            {isOnLivePage ? liveQuestion : activePage?.question}
                          </div>
                        </div>
                      )}

                      {/* ── AI Answer ── clean main area ── */}
                      {(isOnLivePage ? (isStreaming || liveAnswer) : activePage?.answer) && (
                        <div>
                          <div className="flex items-center justify-between mb-2">
                            <div className="flex items-center gap-1.5">
                              <span className="text-[10px] font-bold text-violet-400/80 uppercase tracking-widest">🤖 Ghotly AI Solution</span>
                              {isStreaming && (
                                <span className="w-1.5 h-1.5 bg-violet-400 rounded-full animate-pulse" />
                              )}
                            </div>
                            {!isStreaming && (
                              <CopyButton text={isOnLivePage ? liveAnswer : activePage?.answer || ""} />
                            )}
                          </div>
                          <div className="rounded-xl overflow-hidden border border-violet-500/15 shadow-2xl"
                            style={{ background: "rgba(10,10,14,0.75)" }}>
                            <SolutionCard
                              content={isOnLivePage ? liveAnswer : (activePage?.answer || "")}
                              isStreaming={isStreaming}
                            />
                          </div>
                          <div ref={answerEndRef} />
                        </div>
                      )}

                      {/* Waiting state on live page — clean empty screen */}
                      {isOnLivePage && !isStreaming && !liveAnswer && (
                        <div className="flex flex-col items-center justify-center gap-3 py-12 text-center px-4">
                          <span className="text-3xl">🎙️</span>
                          <div className="flex items-center gap-2">
                            <span className="w-1.5 h-1.5 bg-green-400/60 rounded-full animate-pulse" />
                            <span className="text-[13px] text-white/25 font-sans">
                              {liveActive ? "Listening… speak and click Send to AI" : "Click AI Answer to start listening"}
                            </span>
                          </div>
                          {/* Was previously silent — an active session with zero
                              audio detected for 12s now surfaces exactly why
                              instead of leaving the user staring at nothing. */}
                          {liveActive && audio.statusWarning && (
                            <div className="flex items-start gap-2 px-3 py-2.5 rounded-xl border border-amber-400/25 max-w-[380px]"
                              style={{ background: "rgba(251,191,36,0.08)" }}>
                              <span className="text-[13px] shrink-0">⚠️</span>
                              <p className="text-[10.5px] text-amber-200/85 font-sans leading-relaxed text-left">{audio.statusWarning}</p>
                            </div>
                          )}
                        </div>
                      )}
                    </motion.div>
                  )}
                </AnimatePresence>
                )} {/* end chat conditional */}
              </div>

              {/* ── Input Footer ── */}
              <div className="flex-shrink-0 px-4 py-3 border-t border-white/[0.05]"
                style={{ background: "rgba(10,10,12,0.6)" }}>
                {activeTab === "chat" ? (
                  <form onSubmit={(e) => { e.preventDefault(); handleChatSend(chatInput); }} className="relative">
                    <input
                      type="text" value={chatInput}
                      onChange={(e) => setChatInput(e.target.value)}
                      placeholder="Ask Ghotly AI anything..."
                      disabled={chatStreaming}
                      className="w-full bg-white/[0.05] border border-white/[0.07] hover:border-white/[0.14] focus:border-violet-400/50 rounded-xl pl-4 pr-12 py-2.5 text-[13px] font-sans text-white/90 placeholder:text-white/25 focus:outline-none transition-colors disabled:opacity-40"
                    />
                    <button type="submit" disabled={chatStreaming || !chatInput.trim()}
                      className={`absolute right-2 top-1/2 -translate-y-1/2 w-8 h-8 flex items-center justify-center rounded-xl transition-all ${chatInput.trim() ? "bg-violet-500 text-white hover:bg-violet-400 shadow-md" : "text-white/20"}`}>
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
                        <line x1="22" y1="2" x2="11" y2="13" /><polygon points="22 2 15 22 11 13 2 9 22 2" />
                      </svg>
                    </button>
                  </form>
                ) : (
                  <form onSubmit={(e) => { e.preventDefault(); handleFollowUpSubmit(followUpText); }} className="relative">
                    <input
                      type="text" value={followUpText}
                      onChange={(e) => setFollowUpText(e.target.value)}
                      placeholder="Ask AI anything..."
                      disabled={isStreaming}
                      className="w-full bg-white/[0.05] border border-white/[0.07] hover:border-white/[0.14] focus:border-violet-400/50 rounded-xl pl-4 pr-12 py-2.5 text-[13px] font-sans text-white/90 placeholder:text-white/25 focus:outline-none transition-colors disabled:opacity-40"
                    />
                    <button type="submit" disabled={isStreaming || !followUpText.trim()}
                      className={`absolute right-2 top-1/2 -translate-y-1/2 w-8 h-8 flex items-center justify-center rounded-xl transition-all ${followUpText.trim() ? "bg-violet-500 text-white hover:bg-violet-400 shadow-md" : "text-white/20"}`}>
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
                        <line x1="22" y1="2" x2="11" y2="13" /><polygon points="22 2 15 22 11 13 2 9 22 2" />
                      </svg>
                    </button>
                  </form>
                )}
              </div>
            </div>
          </div>
        </div>
      )}

      </motion.div>

      {/* ── Minimized: just the logo, in the spot the top bar's brand was ── */}
      <AnimatePresence>
        {collapsed && <MinimizedLogo key="minimized-logo" onExpand={handleExpand} live={liveActive} busy={isStreaming} />}
      </AnimatePresence>

      {/* ── Provider Fallback Notice — visible, unlike the old silent Groq
          fallback bug this deliberately avoids repeating ── */}
      <AnimatePresence>
        {fallbackNotice && !error && (
          <motion.div initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }}
            className="absolute bottom-3 left-1/2 -translate-x-1/2 px-4 py-2 rounded-xl pointer-events-auto bg-violet-500/15 border border-violet-500/25 backdrop-blur-md shadow-xl">
            <p className="text-[12px] text-violet-200/90 font-sans flex gap-2 items-center">
              {fallbackNotice}
              <button onClick={() => setFallbackNotice(null)} className="ml-2 text-violet-300/50 hover:text-violet-200 transition-colors">✕</button>
            </p>
          </motion.div>
        )}
      </AnimatePresence>

      {/* ── Error Banner ── */}
      <AnimatePresence>
        {error && (
          <motion.div initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }}
            className="absolute bottom-3 left-1/2 -translate-x-1/2 px-4 py-2 rounded-xl pointer-events-auto bg-red-500/15 border border-red-500/25 backdrop-blur-md shadow-xl">
            <p className="text-[12px] text-red-200/90 font-sans flex gap-2 items-center">
              <span>⚠️</span> {error}
              <button onClick={() => setError(null)} className="ml-2 text-red-300/50 hover:text-red-200 transition-colors">✕</button>
            </p>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
};
