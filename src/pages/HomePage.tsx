import React, { useState, useEffect } from "react";
import { motion } from "framer-motion";
import { useStore } from "../store/useStore";
import { InterviewHistoryModal } from "../components/InterviewHistoryModal";
import { HomeSettingsPanel } from "../components/HomeSettingsPanel";
import { AudioDiagnostics } from "../components/AudioDiagnostics";
import { AI_PROVIDERS } from "./ApiSetupPage";
import { activeProviderKey, isProviderDisabled } from "../lib/providerState";
import { CloakLogo } from "../components/CloakLogo";
import { NotesPanel } from "../components/NotesPanel";
import { useNotesActions } from "../hooks/useNotes";

// Light palette shared by every setup screen. Layout: greeting + readiness chips,
// the one primary action (Start Interview), History, then a small tools grid
// (audio test, settings). API keys and shortcuts stay in Settings.
// Nothing here needs an account: the app opens straight into this screen.
const INK = "#15162b";
const SUBTLE = "#6b7280";
const BORDER = "#e8e8ee";
const SURFACE = "#f7f7fa";
const FAINT = "#9ca3af";

const MoveIcon = () => (
  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="#8b8fa3" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
    <polyline points="5 9 2 12 5 15" /><polyline points="9 5 12 2 15 5" /><polyline points="15 19 12 22 9 19" /><polyline points="19 9 22 12 19 15" />
    <line x1="2" y1="12" x2="22" y2="12" /><line x1="12" y1="2" x2="12" y2="22" />
  </svg>
);
const GearIcon = () => (
  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="#8b8fa3" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="12" cy="12" r="3" />
    <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0-.33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82-.33 1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.09a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
  </svg>
);
const CloseIcon = () => (
  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="#fff" strokeWidth="2.5" strokeLinecap="round">
    <line x1="18" y1="6" x2="6" y2="18" /><line x1="6" y1="6" x2="18" y2="18" />
  </svg>
);

const CONTAINER = { hidden: {}, show: { transition: { staggerChildren: 0.05, delayChildren: 0.12 } } };
const ITEM = { hidden: { opacity: 0, y: 10 }, show: { opacity: 1, y: 0, transition: { duration: 0.32, ease: [0.16, 1, 0.3, 1] as any } } };

type ChipTone = "ok" | "warn" | "off";
const CHIP_TONES: Record<ChipTone, { bg: string; border: string; text: string; dot: string }> = {
  ok:   { bg: "#f0fdf4", border: "#bbf7d0", text: "#15803d", dot: "#22c55e" },
  warn: { bg: "#fffbeb", border: "#fde68a", text: "#b45309", dot: "#f59e0b" },
  off:  { bg: "#f2f3f6", border: "#e8e8ee", text: "#6b7280", dot: "#9ca3af" },
};

const StatusChip: React.FC<{ tone: ChipTone; label: string; value: string; onClick?: () => void; title?: string }> = ({ tone, label, value, onClick, title }) => {
  const c = CHIP_TONES[tone];
  const Tag: any = onClick ? "button" : "div";
  return (
    <Tag
      onClick={onClick}
      title={title}
      className={`flex-1 min-w-0 flex items-center gap-2 px-3 h-9 rounded-xl text-left outline-none ${onClick ? "transition-transform hover:-translate-y-px active:scale-[0.98]" : ""}`}
      style={{ background: c.bg, border: `1px solid ${c.border}` }}
    >
      <span className="relative flex w-2 h-2 shrink-0">
        {tone === "ok" && <span className="absolute inset-0 rounded-full animate-ping opacity-50" style={{ background: c.dot }} />}
        <span className="relative w-2 h-2 rounded-full" style={{ background: c.dot }} />
      </span>
      <span className="min-w-0 leading-tight">
        <span className="block text-[8px] font-black uppercase tracking-[0.12em]" style={{ color: c.text, opacity: 0.7 }}>{label}</span>
        <span className="block text-[10.5px] font-bold truncate" style={{ color: c.text }}>{value}</span>
      </span>
    </Tag>
  );
};

const ToolTile: React.FC<{ icon: React.ReactNode; title: string; desc: string; onClick: () => void }> = ({ icon, title, desc, onClick }) => (
  <motion.button
    whileHover={{ y: -1.5 }}
    whileTap={{ scale: 0.98 }}
    onClick={onClick}
    className="group flex items-center gap-2.5 px-2.5 h-[52px] rounded-2xl text-left outline-none transition-shadow hover:shadow-[0_8px_20px_rgba(20,20,40,0.08)] focus-visible:ring-2 focus-visible:ring-[#c7c9f0]"
    style={{ background: SURFACE, border: `1px solid ${BORDER}` }}
  >
    <span className="w-8 h-8 rounded-[10px] flex items-center justify-center text-[15px] shrink-0" style={{ background: "#fff", border: `1px solid ${BORDER}` }}>{icon}</span>
    <span className="min-w-0 flex-1 leading-tight">
      <span className="block text-[11.5px] font-bold" style={{ color: INK }}>{title}</span>
      <span className="block text-[9.5px] font-medium truncate" style={{ color: FAINT }}>{desc}</span>
    </span>
  </motion.button>
);

export const HomePage: React.FC = () => {
  const { setAppScreen, settings, setSavedProfile, notes } = useStore();
  const { regenerate: regenerateNotes, clear: clearNotes } = useNotesActions();
  const [historyOpen, setHistoryOpen] = useState(false);
  const [historyCount, setHistoryCount] = useState(0);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [audioOpen, setAudioOpen] = useState(false);
  const [firstName, setFirstName] = useState("");

  // Readiness shown before the user starts: is there a usable AI key / Deepgram key?
  const provider = AI_PROVIDERS.find((p) => p.id === settings.activeProvider);
  const aiTone: ChipTone = isProviderDisabled(settings, settings.activeProvider) ? "off" : activeProviderKey(settings) ? "ok" : "warn";
  const aiValue = aiTone === "ok" ? provider?.label || "Ready" : aiTone === "off" ? `${provider?.label || "AI"} is off` : "Add an AI key";
  const hasDeepgram = !!(settings.deepgramApiKey?.trim() || (import.meta as any).env?.VITE_DEEPGRAM_API_KEY);

  useEffect(() => {
    window.cloakiq.getHistory().then((h: any[]) => setHistoryCount(Array.isArray(h) ? h.length : 0)).catch(() => {});
  }, []);
  useEffect(() => {
    if (!historyOpen) window.cloakiq.getHistory().then((h: any[]) => setHistoryCount(Array.isArray(h) ? h.length : 0)).catch(() => {});
  }, [historyOpen]);

  // The resume details are already on this PC — greet by name and keep the
  // store in sync so the session setup screen starts with them filled in.
  useEffect(() => {
    window.cloakiq.getSavedProfile().then((saved: any) => {
      if (!saved) return;
      setSavedProfile(saved);
      setFirstName(String(saved.fullName || "").trim().split(/\s+/)[0] || "");
    }).catch(() => {});
  }, [setSavedProfile]);

  useEffect(() => { window.cloakiq.enableMouse(); }, [historyOpen, settingsOpen, audioOpen]);

  const handleStartInterview = () => setAppScreen("interview-setup");

  return (
    <div
      className="h-screen w-full flex overflow-y-auto"
      style={{ background: "transparent", pointerEvents: "none", fontFamily: "'Inter', -apple-system, sans-serif", userSelect: "none" }}
    >
      <motion.div
        initial={{ opacity: 0, y: 12, scale: 0.97 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        transition={{ duration: 0.35, ease: [0.16, 1, 0.3, 1] }}
        className="w-full max-w-[400px] flex flex-col m-auto shrink-0"
        style={{
          pointerEvents: "auto",
          background: "#ffffff",
          borderRadius: "22px",
          border: `1px solid ${BORDER}`,
          boxShadow: "0 24px 60px rgba(20,20,40,0.28), 0 2px 8px rgba(20,20,40,0.08)",
          overflow: "hidden",
        }}
        onMouseEnter={() => window.cloakiq.enableMouse()}
      >
        {/* ── Header: icon + name + version (left), move/settings/close (right) ── */}
        <div
          className="flex items-center justify-between px-4 py-2.5"
          style={{ WebkitAppRegion: "drag", borderBottom: `1px solid ${BORDER}` } as React.CSSProperties}
        >
          <div className="flex items-center gap-1.5">
            <span style={{ lineHeight: 0 }}><CloakLogo size={22} variant="calm" alt="" /></span>
            <span className="text-[12px] font-bold" style={{ color: INK }}>CloakIQ</span>
            <span className="px-1.5 py-0.5 rounded-full text-[8px] font-black" style={{ background: "#f2f3f6", color: SUBTLE }}>
              v{window.cloakiq.getVersion()}
            </span>
          </div>
          <div className="flex items-center gap-1.5" style={{ WebkitAppRegion: "no-drag" } as React.CSSProperties}>
            <span className="w-6 h-6 rounded-[7px] flex items-center justify-center cursor-move" style={{ background: "#f2f3f6" }} title="Drag to move">
              <MoveIcon />
            </span>
            <button onClick={() => setSettingsOpen(true)} className="w-6 h-6 rounded-[7px] flex items-center justify-center transition-colors hover:bg-[#e8e8ee]" style={{ background: "#f2f3f6" }} title="Settings">
              <GearIcon />
            </button>
            <button onClick={() => window.cloakiq.quit()} className="w-6 h-6 rounded-[7px] flex items-center justify-center transition-colors hover:brightness-95" style={{ background: "#ef4444" }} title="Quit">
              <CloseIcon />
            </button>
          </div>
        </div>

        {/* ── Body ── */}
        <motion.div variants={CONTAINER} initial="hidden" animate="show" className="px-5 pt-4 pb-4 flex flex-col gap-3.5">
          {/* Greeting */}
          <motion.div variants={ITEM} className="flex items-center gap-3">
            <motion.div
              className="relative w-[52px] h-[52px] rounded-full flex items-center justify-center shrink-0"
              style={{ background: "#f2f3f6" }}
            >
              <CloakLogo size={46} variant="hello" alt="" />
              <span className="absolute bottom-0 right-0 w-3 h-3 rounded-full" style={{ background: "#22c55e", border: "2px solid #ffffff" }} />
            </motion.div>
            <div className="min-w-0">
              <p className="text-[15px] font-extrabold leading-tight truncate" style={{ color: INK }}>
                {firstName ? `Welcome back, ${firstName} 👋` : "Ready when you are 👋"}
              </p>
              <p className="text-[11px] font-medium mt-0.5" style={{ color: SUBTLE }}>No account needed — just start.</p>
            </div>
          </motion.div>

          {/* Readiness */}
          <motion.div variants={ITEM} className="flex gap-2">
            <StatusChip
              tone={aiTone}
              label="AI"
              value={aiValue}
              onClick={aiTone === "ok" ? undefined : () => setSettingsOpen(true)}
              title={aiTone === "ok" ? undefined : "Open Settings → API keys"}
            />
            <StatusChip
              tone={hasDeepgram ? "ok" : "warn"}
              label="Audio"
              value={hasDeepgram ? "Deepgram ready" : "Add Deepgram key"}
              onClick={hasDeepgram ? undefined : () => setSettingsOpen(true)}
              title={hasDeepgram ? undefined : "Open Settings → API keys"}
            />
          </motion.div>

          {/* Primary action */}
          <motion.div variants={ITEM}>
            <motion.button
              whileHover={{ scale: 1.015, y: -1 }}
              whileTap={{ scale: 0.98 }}
              onClick={handleStartInterview}
              className="relative w-full h-[52px] rounded-full flex items-center justify-center gap-2 outline-none border-none overflow-hidden cursor-pointer"
              style={{ background: INK, color: "#fff", boxShadow: "0 8px 22px rgba(21,22,43,0.30)" }}
            >
              <motion.span
                aria-hidden
                className="absolute top-0 bottom-0 w-16 pointer-events-none"
                style={{ background: "linear-gradient(90deg, transparent, rgba(255,255,255,0.16), transparent)", skewX: -20 }}
                initial={{ x: "-150%" }}
                animate={{ x: ["-150%", "700%"] }}
                transition={{ duration: 1.6, ease: "easeInOut", repeat: Infinity, repeatDelay: 3.5 }}
              />
              <span className="text-[16px]">⚡</span>
              <span className="text-[14px] font-bold">Start Interview</span>
            </motion.button>
          </motion.div>

          {/* The AI notes for the call that just ended. */}
          {notes.status !== "idle" && (
            <motion.div variants={ITEM}>
              <NotesPanel notes={notes} onRegenerate={() => { void regenerateNotes(); }} onClear={clearNotes} />
            </motion.div>
          )}

          {/* History */}
          <motion.div variants={ITEM} className="grid grid-cols-1 gap-2">
            <motion.button
              whileHover={{ scale: 1.02, y: -1 }}
              whileTap={{ scale: 0.98 }}
              onClick={() => setHistoryOpen(true)}
              className="h-11 rounded-full flex items-center justify-center gap-2 outline-none"
              style={{ background: "#f2f3f6", color: INK, border: `1px solid ${BORDER}` }}
            >
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke={INK} strokeWidth="2.3" strokeLinecap="round"><circle cx="12" cy="12" r="10" /><polyline points="12 6 12 12 16 14" /></svg>
              <span className="text-[12.5px] font-bold">History</span>
              {historyCount > 0 && (
                <span className="px-1.5 py-0.5 rounded-full text-[9px] font-black" style={{ background: "#e8e8ee", color: SUBTLE }}>{historyCount}</span>
              )}
            </motion.button>
          </motion.div>

          {/* Tools */}
          <motion.div variants={ITEM}>
            <p className="text-[9px] font-black uppercase tracking-[0.14em] mb-2 px-0.5" style={{ color: FAINT }}>Tools</p>
            <div className="grid grid-cols-2 gap-2">
              <ToolTile icon="🎙️" title="Audio test" desc="Check mic & audio" onClick={() => setAudioOpen(true)} />
              <ToolTile icon="⚙️" title="Settings" desc="Keys & shortcuts" onClick={() => setSettingsOpen(true)} />
            </div>
          </motion.div>
        </motion.div>
      </motion.div>

      <InterviewHistoryModal open={historyOpen} onClose={() => setHistoryOpen(false)} />
      {audioOpen && <AudioDiagnostics onClose={() => setAudioOpen(false)} />}
      {settingsOpen && <HomeSettingsPanel onClose={() => setSettingsOpen(false)} />}
    </div>
  );
};
