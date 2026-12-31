// The "Listening" choice shared by setup and Settings: Deepgram
// (online, needs a key) or TinyASR (free, on-device; the model
// downloads itself when chosen and can be deleted again to free the
// space). Mirrors the Rust app's TinyAsrCard; the model work happens
// in the main process (electron/tinyasr.ts).

import { useEffect, useRef, useState } from "react";
import type { TinyAsrDownloadState, TinyAsrStatus } from "../lib/tinyasr";

const INK = "#15162b";
const SUBTLE = "#6b7280";
const FAINT = "#9ca3af";
const BORDER = "#e8e8ee";
const PANEL_BG = "#f7f7fa";
const ACCENT_BG = "#f0f0fb";
const ACCENT_BORDER = "#c7c9f0";
const GREEN = "#16a34a";
const AMBER = "#b45309";

export type SpeechEngine = "deepgram" | "tinyasr";

interface TinyAsrPanelProps {
  engine: SpeechEngine;
  onEngineChange: (engine: SpeechEngine) => void;
  /** The TinyASR language code the status and download are for. */
  language: string;
  /** Settings variant: the editable TinyASR language code input. */
  onLanguageChange?: (code: string) => void;
  /** Reports whether the model for `language` is ready to listen with. */
  onReadyChange?: (ready: boolean) => void;
}

export default function TinyAsrPanel({
  engine,
  onEngineChange,
  language,
  onLanguageChange,
  onReadyChange,
}: TinyAsrPanelProps) {
  const [status, setStatus] = useState<TinyAsrStatus | null>(null);
  const [download, setDownload] = useState<TinyAsrDownloadState | null>(null);
  const previousEngine = useRef(engine);

  const refresh = async () => {
    try {
      const next = (await window.cloakiq.tinyasrStatus(language)) as TinyAsrStatus;
      setStatus(next);
    } catch {
      // Main process unavailable (tests/storybook) — the panel just
      // stays in its loading words.
    }
  };

  useEffect(() => {
    void refresh();
    const off = window.cloakiq.onTinyasrDownload((state) => {
      setDownload(state);
      if (state.done && !state.error) void refresh();
    });
    return off;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [language]);

  useEffect(() => {
    onReadyChange?.(status?.ready ?? false);
  }, [status, onReadyChange]);

  // Choosing TinyASR sets it up: when the engine switches to it and
  // its model is not here yet, the download starts itself (opening
  // Settings with TinyASR already chosen does not — only choosing it).
  const switchingToTinyasr = previousEngine.current !== "tinyasr" && engine === "tinyasr";
  useEffect(() => {
    previousEngine.current = engine;
    if (
      switchingToTinyasr &&
      status &&
      status.known &&
      !status.ready &&
      !download?.active
    ) {
      void window.cloakiq.tinyasrDownload(language).then(setDownload).catch(() => {});
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, status]);

  const startDownload = async () => {
    try {
      setDownload(await window.cloakiq.tinyasrDownload(language));
    } catch {
      // The broadcast carries failures too; nothing more to do here.
    }
  };

  const deleteModel = async () => {
    try {
      await window.cloakiq.tinyasrDelete();
      setDownload({ received: 0, done: false, active: false, error: null });
      await refresh();
    } catch {
      // Status refresh on next mount reports what actually happened.
    }
  };

  const downloading = download?.active ?? false;
  const ready = status?.ready ?? false;
  const statusText = !status
    ? "Checking the downloaded models…"
    : status.ready
      ? `The ${status.label} model is downloaded (${Math.round(
          status.bytes / 1_000_000,
        )} MB) and recognizes speech on this computer.`
      : !status.known
        ? "TinyASR has no model for this language. Deepgram covers it."
        : status.packs.length > 0
          ? `A ${status.packs[0].label} model is downloaded, but this language uses the ${status.label} pack.`
          : `No model downloaded yet. The ${status.label} pack is free, about 32 MB.`;
  const downloadText = downloading
    ? `Downloading… ${(download!.received / 1_000_000).toFixed(1)} MB received`
    : download?.error
      ? `Download failed: ${download.error}`
      : download?.done && ready
        ? "Download complete."
        : null;

  const engineButton = (value: SpeechEngine, label: string, sub: string) => {
    const selected = engine === value;
    return (
      <button
        onClick={() => onEngineChange(value)}
        className="flex-1 rounded-xl px-3 py-2 text-left outline-none transition-all"
        style={{
          background: selected ? ACCENT_BG : PANEL_BG,
          border: `1px solid ${selected ? ACCENT_BORDER : BORDER}`,
          boxShadow: selected ? "0 0 0 3px rgba(91,93,168,0.12)" : "none",
        }}
      >
        <span className="block text-[12px] font-extrabold" style={{ color: INK }}>
          {label}
        </span>
        <span className="block text-[10px] font-medium" style={{ color: SUBTLE }}>
          {sub}
        </span>
      </button>
    );
  };

  return (
    <div className="flex flex-col gap-2">
      <div className="flex gap-2">
        {engineButton("deepgram", "Deepgram (online)", "A key is needed; most accurate")}
        {engineButton("tinyasr", "TinyASR (this computer)", "Free model; works offline")}
      </div>

      <p className="px-0.5 text-[11px] font-medium leading-snug" style={{ color: SUBTLE }}>
        {statusText}
      </p>

      {onLanguageChange && (
        <input
          type="text"
          value={language}
          onChange={(e) => onLanguageChange(e.target.value.trim())}
          placeholder="Language code — e.g. hi, en (blank = English)"
          spellCheck={false}
          autoComplete="off"
          className="h-8 w-full rounded-xl px-3 text-[10px] font-mono outline-none transition-all focus:bg-white focus:shadow-[0_0_0_3px_rgba(91,93,168,0.12)]"
          style={{ background: PANEL_BG, border: `1px solid ${BORDER}`, color: INK }}
        />
      )}

      <div className="flex items-center gap-2">
        <button
          onClick={() => void startDownload()}
          disabled={ready || downloading || status?.known === false}
          className="rounded-full px-3.5 py-1.5 text-[11px] font-extrabold transition-opacity"
          style={{
            background: INK,
            color: "#fff",
            opacity: ready || downloading || status?.known === false ? 0.35 : 1,
            cursor: ready || downloading || status?.known === false ? "not-allowed" : "pointer",
          }}
        >
          {ready ? "Model downloaded" : downloading ? "Downloading…" : "Download the model (about 32 MB)"}
        </button>
        {(status?.packs.length ?? 0) > 0 && (
          <button
            onClick={() => void deleteModel()}
            className="rounded-full px-3.5 py-1.5 text-[11px] font-extrabold"
            style={{ background: PANEL_BG, border: `1px solid ${BORDER}`, color: INK }}
          >
            Delete the model
          </button>
        )}
      </div>

      {downloadText && (
        <p
          className="px-0.5 text-[10px] font-semibold leading-snug"
          style={{ color: download?.error ? AMBER : ready && download?.done ? GREEN : FAINT }}
        >
          {downloadText}
        </p>
      )}
    </div>
  );
}
