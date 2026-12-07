import React, { useEffect } from "react";
import { motion, AnimatePresence } from "framer-motion";
import { useStore } from "./store/useStore";
import { HomePage } from "./pages/HomePage";
import { InterviewSetupPage } from "./pages/InterviewSetupPage";
import { ApiSetupPage, AI_PROVIDERS } from "./pages/ApiSetupPage";
import { AudioSetupPage } from "./pages/AudioSetupPage";
import { Home } from "./pages/Home";
import { SplashScreen } from "./components/SplashScreen";
import { MeetingPrompt } from "./components/MeetingPrompt";
import "./styles/global.css";

// Mirrors REMAPPABLE_SHORTCUTS' labels in the settings panel — kept as a small
// local map here since that file isn't shared with App.tsx.
const SHORTCUT_LABELS: Record<string, string> = {
  captureAndSolve: "Screenshot (Ctrl+E)",
  solve: "Ask AI (Ctrl+Enter)",
  toggleVisibility: "Show / Hide (Ctrl+B)",
  startOver: "Start Over (Ctrl+G)",
  nextQuestion: "Next Question (Ctrl+N)",
  manualSend: "Send to AI (Ctrl+0)",
  prevQuestion: "Scroll Up (Ctrl+8)",
  nextQuestionPage: "Scroll Down (Ctrl+2)",
};

const App: React.FC = () => {
  const { appScreen, setSettings, setHistory } = useStore();
  const [showSplash, setShowSplash] = React.useState(true);
  const [appReady, setAppReady] = React.useState(false);
  const [hotkeyConflict, setHotkeyConflict] = React.useState<string[] | null>(null);

  useEffect(() => {
    const loadData = async () => {
      try {
        const [savedSettings, savedHistory] = await Promise.all([
          window.cloakiq.getSettings(),
          window.cloakiq.getHistory(),
        ]);
        if (savedSettings) {
          // Build-time VITE_*_API_KEY vars are meant only to seed a *first*
          // install that has no saved key yet — env var used to take priority
          // over the saved key even after a user explicitly cleared it in
          // Settings (savedSettings.apiKeys.gemini === ""), silently
          // resurrecting a key they'd removed, on every single launch. `??`
          // (not `||`) matters here: an explicitly-cleared "" must NOT fall
          // through — only a truly absent (undefined) saved key should.
          const merged = {
            ...savedSettings,
            apiKeys: {
              ...savedSettings.apiKeys,
              gemini:    savedSettings.apiKeys?.gemini    ?? import.meta.env.VITE_GEMINI_API_KEY    ?? "",
              groq:      savedSettings.apiKeys?.groq      ?? import.meta.env.VITE_GROQ_API_KEY      ?? "",
              openai:    savedSettings.apiKeys?.openai    ?? import.meta.env.VITE_OPENAI_API_KEY    ?? "",
              anthropic: savedSettings.apiKeys?.anthropic ?? import.meta.env.VITE_ANTHROPIC_API_KEY ?? "",
            },
            deepgramApiKey: savedSettings.deepgramApiKey ?? import.meta.env.VITE_DEEPGRAM_API_KEY ?? "",
          };
          // A provider can retire a model after a user already saved it as their active choice
          // (e.g. NVIDIA's mixtral-8x7b-instruct-v0.1 was pulled from their catalog entirely) —
          // every call then fails with that provider's own "model not found / end of life" error,
          // with no in-app way to notice short of reopening Settings and reselecting one by hand.
          // Falls back to that provider's current first-listed model, same safe default already
          // used when the settings panel can't find the saved model in the live list.
          const activeProviderCfg = AI_PROVIDERS.find((p) => p.id === merged.activeProvider);
          if (activeProviderCfg && !activeProviderCfg.models.includes(merged.activeModel)) {
            merged.activeModel = activeProviderCfg.models[0];
          }
          setSettings(merged);
          // the window opacity chosen in Settings (20-100%) comes back after a restart; 0 (hidden) never does
          window.cloakiq.setOpacity(typeof merged.opacity === "number" ? Math.min(Math.max(merged.opacity, 0.2), 1) : 1);
        }
        if (savedHistory) setHistory(savedHistory);
      } catch (err) {
        // Used to assume any failure here meant "first run" — a genuinely
        // corrupted/unreadable electron-store file (e.g. an interrupted write
        // during a crash) hits this exact path too, silently dropping a
        // returning user's settings/history with zero indication their
        // data failed to load rather than never having existed. Still
        // proceeds with defaults either way (that's the only reasonable
        // recovery), but now at least it's not silent.
        console.error("[CloakIQ] Failed to load saved app data:", err);
      }
      setAppReady(true);
    };
    loadData();
  }, []);

  useEffect(() => {
    window.cloakiq.enableMouse();
    const t1 = setTimeout(() => window.cloakiq.enableMouse(), 100);
    const t2 = setTimeout(() => window.cloakiq.enableMouse(), 400);
    return () => { clearTimeout(t1); clearTimeout(t2); };
  }, [appScreen]);

  // Meeting detection. The main process only reports that a meeting app
  // started or stopped; what to do about it is decided here.
  useEffect(() => {
    const store = useStore.getState();
    window.cloakiq.getAudioReady?.().then((ready) => store.setAudioReady(!!ready)).catch(() => {});
    const offReady = window.cloakiq.onAudioReady?.(() => useStore.getState().setAudioReady(true));
    const offDetected = window.cloakiq.onMeetingDetected?.((meeting) => {
      const s = useStore.getState();
      s.setMeetingEnded(null);
      // Always-start: no prompt. Listening still waits for the audio source.
      if (s.settings.autoStartMeetings) {
        s.setAutoStartLive(true);
        s.setAppScreen("interview");
      } else {
        s.setMeeting(meeting);
      }
    });
    const offEnded = window.cloakiq.onMeetingEnded?.((meeting) => {
      const s = useStore.getState();
      s.setMeeting(null);
      s.setAutoStartLive(false);
      if (s.isLive) s.setMeetingEnded(meeting);
    });
    return () => { offReady?.(); offDetected?.(); offEnded?.(); };
  }, []);

  useEffect(() => {
    window.cloakiq.getPendingHotkeyConflict().then((pending) => {
      if (pending && pending.length) setHotkeyConflict(pending);
    });
    const offHotkeyConflict = window.cloakiq.onHotkeyConflict((failed) => {
      if (failed && failed.length) setHotkeyConflict(failed);
    });
    return () => offHotkeyConflict();
  }, []);

  useEffect(() => {
    const offShow = window.cloakiq.onShow(() => {
      setTimeout(() => {
        if (useStore.getState().appScreen !== "interview") window.cloakiq.enableMouse();
      }, 60);
    });
    return () => offShow();
  }, []);

  if (showSplash || !appReady) return <SplashScreen onComplete={() => setShowSplash(false)} />;

  const SETUP_STEPS = [
    { key: "interview-setup", label: "Session",  icon: "🎯" },
    { key: "audio-setup",     label: "Audio",    icon: "🎙️" },
  ] as const;

  const StepIndicator = () => {
    const currentIdx = SETUP_STEPS.findIndex(s => s.key === appScreen);
    return (
      <div
        className="fixed top-2 left-1/2 -translate-x-1/2 z-[9999] flex items-center gap-1 px-3 py-1.5 rounded-full"
        style={{ background: "rgba(10,10,14,0.92)", border: "1px solid rgba(255,255,255,0.1)", backdropFilter: "blur(20px)", boxShadow: "0 4px 16px rgba(0,0,0,0.4)", pointerEvents: "none" }}
      >
        {SETUP_STEPS.map((step, i) => {
          const isDone   = i < currentIdx;
          const isActive = i === currentIdx;
          return (
            <React.Fragment key={step.key}>
              <div className="flex items-center gap-1">
                <div
                  className="w-5 h-5 rounded-full flex items-center justify-center text-[9px] font-black transition-all"
                  style={{
                    background: isDone ? "#10b981" : isActive ? "rgba(235,146,69,0.9)" : "rgba(255,255,255,0.08)",
                    border: `1px solid ${isDone ? "#059669" : isActive ? "#eb9245" : "rgba(255,255,255,0.12)"}`,
                    color: isDone || isActive ? "#fff" : "rgba(255,255,255,0.3)",
                  }}
                >
                  {isDone ? "✓" : step.icon}
                </div>
                <span className="text-[9px] font-bold" style={{ color: isActive ? "rgba(255,255,255,0.85)" : isDone ? "#10b981" : "rgba(255,255,255,0.25)" }}>
                  {step.label}
                </span>
              </div>
              {i < SETUP_STEPS.length - 1 && <div className="w-4 h-px mx-0.5" style={{ background: isDone ? "#10b981" : "rgba(255,255,255,0.1)" }} />}
            </React.Fragment>
          );
        })}
      </div>
    );
  };

  if (appScreen === "interview-setup") return <><StepIndicator /><InterviewSetupPage /></>;
  if (appScreen === "api-setup")       return <><StepIndicator /><ApiSetupPage /></>;
  if (appScreen === "audio-setup")     return <><StepIndicator /><AudioSetupPage /></>;

  const hotkeyConflictBanner = (
    <AnimatePresence>
      {hotkeyConflict && hotkeyConflict.length > 0 && (
        <motion.div
          initial={{ opacity: 0, y: -20 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: -20 }}
          transition={{ type: "spring", stiffness: 350, damping: 25 }}
          className="fixed top-3 left-1/2 -translate-x-1/2 z-[9999] flex items-start gap-3 px-4 py-3 rounded-2xl"
          style={{
            background: "linear-gradient(135deg, #0e0e14 0%, #14141c 100%)",
            border: "1px solid rgba(251,191,36,0.35)",
            boxShadow: "0 12px 40px rgba(0,0,0,0.6)",
            pointerEvents: "auto",
            maxWidth: "360px",
          }}
          onMouseEnter={() => window.cloakiq.enableMouse()}
        >
          <span className="text-[16px] shrink-0">⚠️</span>
          <div className="flex-1 min-w-0">
            <p className="text-[11px] font-extrabold text-amber-300 leading-tight">
              {hotkeyConflict.length} shortcut{hotkeyConflict.length > 1 ? "s" : ""} blocked by another app
            </p>
            <p className="text-[10px] text-white/55 font-sans mt-1 leading-relaxed">
              {hotkeyConflict.map((a) => SHORTCUT_LABELS[a] || a).join(", ")} — another running app already uses that key combo. Change it in Settings → Keyboard Shortcuts.
            </p>
          </div>
          <button
            onClick={() => setHotkeyConflict(null)}
            className="w-6 h-6 flex items-center justify-center rounded-lg text-white/40 hover:text-white hover:bg-white/10 transition-all cursor-pointer shrink-0"
          >
            <svg width="9" height="9" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
              <line x1="18" y1="6" x2="6" y2="18" /><line x1="6" y1="6" x2="18" y2="18" />
            </svg>
          </button>
        </motion.div>
      )}
    </AnimatePresence>
  );

  if (appScreen === "interview") return <><Home />{hotkeyConflictBanner}<MeetingPrompt /></>;
  return <><HomePage />{hotkeyConflictBanner}<MeetingPrompt /></>;
};

export default App;
