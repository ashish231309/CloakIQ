import React, { useState, useEffect, useRef } from "react";
import { motion } from "framer-motion";
import { useStore } from "../store/useStore";
import TinyAsrPanel, { type SpeechEngine } from "../components/TinyAsrPanel";
import type { ProviderName } from "../lib/ai";
import { MODEL_QUALITY } from "../lib/ai/catalog";
import { NVIDIA_MODELS } from "../lib/ai/nvidia";
import { REQUESTY_MODELS } from "../lib/ai/requesty";
import { COHERE_MODELS } from "../lib/ai/cohere";
import { HUGGINGFACE_MODELS } from "../lib/ai/huggingface";
import { OPENROUTER_FREE_MODELS } from "../lib/ai/openrouter";
import { withoutDisabled } from "../lib/providerState";
import { getModelSpeed, groupModelsByTier, hasMeasurements, pickFastestGood, speedLabel } from "../lib/ai/speed";
import { applyFastestDefault, markModelChosen, timeProviderModels } from "../lib/modelTiming";

export interface AIProviderConfig {
  id: ProviderName;
  label: string;
  icon: string;
  badge: string;
  badgeColor: string;
  badgeBorder: string;
  badgeText: string;
  url: string;
  ph: string;
  models: string[];
  modelLabels: Record<string, string>;
  // Editorial quality tier per model, used only to choose the default live
  // model: 1 = lite/tiny (too weak to be the default), 2 = standard,
  // 3 = flagship or a router ("Auto"). Unlisted models count as 2. The table
  // itself is MODEL_QUALITY in lib/ai/catalog.ts, which the fallback chain
  // reads too.
  modelQuality?: Record<string, 1 | 2 | 3>;
}

// Explicitly typed as ProviderName[] — without this, `id` widens to plain
// `string`, which meant `setActiveProv(p.id)` calls below didn't actually
// type-check against the store's ProviderName union (caught by `tsc`, not by
// `vite build`, so it silently worked at runtime but wasn't real type safety).
export const AI_PROVIDERS: AIProviderConfig[] = [
  {
    id: "groq", label: "Groq", icon: "⚡", badge: "FAST", badgeColor: "rgba(139,92,246,0.15)", badgeBorder: "rgba(139,92,246,0.3)", badgeText: "#a78bfa",
    url: "https://console.groq.com/keys", ph: "gsk_…",
    // Llama 4 Scout was removed from Groq's catalog (production and preview) and was
    // erroring "model does not exist" for every user — do not re-add it. Groq has no
    // vision model right now, so all options here are text-only.
    // llama-3.3-70b-versatile / llama-3.1-8b-instant shut down 08/16/26 (Groq's
    // own deprecation schedule) — removed rather than left in to start failing.
    models: ["openai/gpt-oss-120b", "openai/gpt-oss-20b"],
    modelLabels: { "openai/gpt-oss-120b": "GPT-OSS 120B — FREE", "openai/gpt-oss-20b": "GPT-OSS 20B — FREE + FAST" },
    modelQuality: MODEL_QUALITY.groq,
  },
  {
    id: "gemini", label: "Gemini", icon: "🔵", badge: "FREE", badgeColor: "rgba(59,130,246,0.12)", badgeBorder: "rgba(59,130,246,0.3)", badgeText: "#60a5fa",
    url: "https://aistudio.google.com/app/apikey", ph: "AIza…",
    // gemini-3.5-flash and gemini-pro-latest were never real Google model IDs — see
    // the matching comment in lib/ai/gemini.ts for how that was confirmed and what
    // replaced them. Keep this list in sync with that file's listModels().
    models: ["gemini-3.6-flash", "gemini-3.8-flash", "gemini-3.1-flash-lite"],
    modelLabels: { "gemini-3.6-flash": "Gemini 3.6 Flash — FREE · Fast & smart", "gemini-3.8-flash": "Gemini 3.8 Flash — FREE · Newest, deepest", "gemini-3.1-flash-lite": "Gemini 3.1 Lite — FREE · Fastest (~2s)" },
    modelQuality: MODEL_QUALITY.gemini,
  },
  {
    // Was a hardcoded "16 FREE" string that drifted from reality: the real list below
    // got trimmed from 16 models down to 6 (2 of which had gone dead) at some point
    // without anyone updating this badge to match. Derived from the real list length
    // now (minus 1 for "Auto", which isn't itself one of the free models being
    // counted) so it can't silently go stale like that again.
    id: "openrouter", label: "OpenRouter", icon: "🔀", badge: `${OPENROUTER_FREE_MODELS.length - 1} FREE`, badgeColor: "rgba(34,197,94,0.1)", badgeBorder: "rgba(34,197,94,0.28)", badgeText: "#4ade80",
    url: "https://openrouter.ai/keys", ph: "sk-or-…",
    models: OPENROUTER_FREE_MODELS.map(m => m.id),
    modelLabels: Object.fromEntries(OPENROUTER_FREE_MODELS.map(m => [m.id, `${m.name} — FREE`])),
    modelQuality: MODEL_QUALITY.openrouter,
  },
  {
    id: "nvidia", label: "NVIDIA", icon: "🟢", badge: "FREE", badgeColor: "rgba(34,197,94,0.1)", badgeBorder: "rgba(34,197,94,0.25)", badgeText: "#4ade80",
    url: "https://build.nvidia.com/", ph: "nvapi-…",
    models: NVIDIA_MODELS.map(m => m.id),
    modelLabels: Object.fromEntries(NVIDIA_MODELS.map(m => [m.id, `${m.name} — FREE`])),
  },
  {
    // 200 requests a day across the $0 models, no card — see lib/ai/requesty.ts.
    id: "requesty", label: "Requesty", icon: "🔶", badge: "FREE", badgeColor: "rgba(249,115,22,0.12)", badgeBorder: "rgba(249,115,22,0.3)", badgeText: "#fb923c",
    url: "https://app.requesty.ai/api-keys", ph: "Requesty key…",
    models: REQUESTY_MODELS.map(m => m.id),
    modelLabels: Object.fromEntries(REQUESTY_MODELS.map(m => [m.id, `${m.name} — FREE`])),
  },
  {
    // Trial key: free, no card — 1,000 calls a month (see lib/ai/cohere.ts).
    id: "cohere", label: "Cohere", icon: "🔷", badge: "FREE TRIAL", badgeColor: "rgba(45,212,191,0.12)", badgeBorder: "rgba(45,212,191,0.3)", badgeText: "#5eead4",
    url: "https://dashboard.cohere.com/api-keys", ph: "Cohere key…",
    models: COHERE_MODELS.map(m => m.id),
    modelLabels: Object.fromEntries(COHERE_MODELS.map(m => [m.id, `${m.name} — FREE TRIAL`])),
  },
  {
    // One token for the whole router, but free accounts get no inference
    // credits: calls answer 402 until credits are bought (or PRO).
    // See lib/ai/huggingface.ts.
    id: "huggingface", label: "Hugging Face", icon: "🤗", badge: "CREDITS", badgeColor: "rgba(234,179,8,0.12)", badgeBorder: "rgba(234,179,8,0.3)", badgeText: "#facc15",
    url: "https://huggingface.co/settings/tokens", ph: "hf_…",
    models: HUGGINGFACE_MODELS.map(m => m.id),
    modelLabels: Object.fromEntries(HUGGINGFACE_MODELS.map(m => [m.id, `${m.name} — CREDITS`])),
  },
  {
    id: "openai", label: "OpenAI", icon: "🟣", badge: "PAID", badgeColor: "rgba(168,85,247,0.12)", badgeBorder: "rgba(168,85,247,0.3)", badgeText: "#c084fc",
    url: "https://platform.openai.com/api-keys", ph: "sk-…",
    models: ["gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna", "gpt-4o"],
    modelLabels: { "gpt-5.6-sol": "GPT-5.6 Sol — Flagship", "gpt-5.6-terra": "GPT-5.6 Terra — Balanced", "gpt-5.6-luna": "GPT-5.6 Luna — Fast", "gpt-4o": "GPT-4o — Legacy" },
    modelQuality: MODEL_QUALITY.openai,
  },
  {
    id: "anthropic", label: "Anthropic", icon: "🟠", badge: "PAID", badgeColor: "rgba(217,119,6,0.12)", badgeBorder: "rgba(217,119,6,0.3)", badgeText: "#f59e0b",
    url: "https://console.anthropic.com/settings/keys", ph: "sk-ant-…",
    // claude-sonnet-4-5-20250929 is deprecated and retires 2026-11-30 — see the
    // matching comment in lib/ai/anthropic.ts. Keep this list in sync with that
    // file's listModels().
    models: ["claude-sonnet-5", "claude-opus-5", "claude-haiku-4-5-20251001", "claude-sonnet-5-5"],
    modelLabels: { "claude-sonnet-5": "Claude Sonnet 5 — Balanced", "claude-opus-5": "Claude Opus 5 — Most Capable", "claude-haiku-4-5-20251001": "Claude Haiku 4.5 — Fastest", "claude-sonnet-5-5": "Claude Sonnet 5.5 — Newest" },
    modelQuality: MODEL_QUALITY.anthropic,
  },
  {
    id: "grok", label: "Grok (xAI)", icon: "⬛", badge: "PAID", badgeColor: "rgba(255,255,255,0.1)", badgeBorder: "rgba(255,255,255,0.25)", badgeText: "#e5e7eb",
    url: "https://console.x.ai/", ph: "xai-…",
    models: ["grok-4.6", "grok-4.5", "grok-4.3"],
    modelLabels: { "grok-4.6": "Grok 4.6 — Latest", "grok-4.5": "Grok 4.5", "grok-4.3": "Grok 4.3" },
    modelQuality: MODEL_QUALITY.grok,
  },
];

export type TestKeyResult = { status: "valid" | "invalid"; message: string };

// Extracted out of ApiSetupPage's handleTestKey so the Settings panel can run
// the exact same real API-key tests (endpoints, headers, timeouts, CORS-proxy
// routing) without duplicating — and risking drifting from — this logic in a
// second place. The key is only ever sent to the provider it belongs to.
export async function testApiKey(
  providerId: string,
  apiKey: string,
  selectedModel?: string,
): Promise<TestKeyResult> {
  const key = apiKey.trim();
  if (!key) return { status: "invalid", message: "Enter an API key first" };

  try {
    if (providerId === "deepgram") {
      const silentWav = new Uint8Array([
        0x52,0x49,0x46,0x46, 0x24,0x00,0x00,0x00, 0x57,0x41,0x56,0x45,
        0x66,0x6d,0x74,0x20, 0x10,0x00,0x00,0x00, 0x01,0x00,0x01,0x00,
        0x44,0xac,0x00,0x00, 0x88,0x58,0x01,0x00, 0x02,0x00,0x10,0x00,
        0x64,0x61,0x74,0x61, 0x00,0x00,0x00,0x00
      ]);
      const res = await fetch("https://api.deepgram.com/v1/listen?model=nova-2", {
        method: "POST",
        headers: { Authorization: `Token ${key}`, "Content-Type": "audio/wav" },
        body: silentWav,
        signal: AbortSignal.timeout(10000),
      });
      return res.ok
        ? { status: "valid", message: "Deepgram Key Valid! ⚡" }
        : { status: "invalid", message: `Invalid Key (HTTP ${res.status})` };
    }
    if (providerId === "gemini") {
      // A listing, not a one-word answer: whether the key is accepted must
      // not hinge on any one model existing. This used to ask the fallback
      // model "gemini-3.5-flash", which never existed, so every key came
      // back "Invalid Gemini Key" (404) however new it was. The models
      // listing costs nothing and answers for the key alone. (The
      // selectedModel argument is not needed for it.)
      const res = await fetch("https://generativelanguage.googleapis.com/v1beta/models", {
        method: "GET",
        headers: { "x-goog-api-key": key },
        signal: AbortSignal.timeout(10000),
      });
      if (res.ok) return { status: "valid", message: "Gemini Key Valid! 🔵" };
      const errData = await res.json().catch(() => ({}));
      const errMsg = errData.error?.message || `Invalid Key (HTTP ${res.status})`;
      // Google's own words, however long: a free-tier refusal ("The Gemini
      // API free tier is not available for this project") looks nothing like
      // a bad key, and hiding it behind "Invalid Gemini Key" sends the user
      // to mint new keys that fail in exactly the same way.
      return { status: "invalid", message: errMsg };
    }
    if (providerId === "groq") {
      const res = await fetch("https://api.groq.com/openai/v1/chat/completions", {
        method: "POST",
        headers: { Authorization: `Bearer ${key}`, "Content-Type": "application/json" },
        body: JSON.stringify({ model: selectedModel || "openai/gpt-oss-120b", messages: [{ role: "user", content: "hi" }], max_tokens: 1 }),
        signal: AbortSignal.timeout(10000),
      });
      return res.ok
        ? { status: "valid", message: "Groq Key Valid! ⚡" }
        : { status: "invalid", message: `Invalid Key (HTTP ${res.status})` };
    }
    if (providerId === "openrouter") {
      const res = await fetch("https://openrouter.ai/api/v1/auth/key", {
        headers: { Authorization: `Bearer ${key}` },
        signal: AbortSignal.timeout(10000),
      });
      const data = await res.json().catch(() => ({}));
      return res.ok && data?.data
        ? { status: "valid", message: "OpenRouter Key Valid! 🔀" }
        : { status: "invalid", message: `Invalid Key (HTTP ${res.status})` };
    }
    if (providerId === "nvidia") {
      // NVIDIA's API blocks direct browser-origin requests (CORS) — goes
      // through the same Electron main-process proxy the real provider uses.
      const result = await window.cloakiq.nvidiaTestKey(key);
      return result.ok
        ? { status: "valid", message: "NVIDIA Key Valid! 🟢" }
        : { status: "invalid", message: `Invalid Key (HTTP ${result.status})` };
    }
    if (providerId === "requesty" || providerId === "cohere") {
      // Neither vendor allows direct browser-origin calls (CORS) —
      // through the same Electron main-process proxy the real providers
      // use. The test is a one-token answer from the chosen (or default)
      // model.
      const label = providerId === "requesty" ? "Requesty" : "Cohere";
      const call = providerId === "requesty" ? window.cloakiq.requestyApiCall : window.cloakiq.cohereApiCall;
      const result = await call(key, {
        model: selectedModel || (providerId === "requesty" ? "nvidia/nemotron-3-ultra-550b-a55b" : "command-a-plus-05-2026"),
        messages: [{ role: "user", content: "hi" }],
        max_tokens: 1,
      });
      const icon = providerId === "requesty" ? "🔶" : "🔷";
      return result.ok
        ? { status: "valid", message: `${label} Key Valid! ${icon}` }
        : { status: "invalid", message: `Invalid Key (HTTP ${result.status})` };
    }
    if (providerId === "huggingface") {
      // The listing, not a one-token answer: a free account has no
      // inference credits, so an answer would 402 however good the token
      // is. The listing validates the token itself and costs nothing —
      // the same reason NVIDIA's test is a listing. Through the Electron
      // proxy, like the real provider.
      const result = await window.cloakiq.huggingfaceTestKey(key);
      return result.ok
        ? { status: "valid", message: "Hugging Face Key Valid! 🤗" }
        : { status: "invalid", message: `Invalid Key (HTTP ${result.status})` };
    }
    if (providerId === "openai") {
      const res = await fetch("https://api.openai.com/v1/chat/completions", {
        method: "POST",
        headers: { Authorization: `Bearer ${key}`, "Content-Type": "application/json" },
        body: JSON.stringify({ model: selectedModel || "gpt-4o", messages: [{ role: "user", content: "hi" }], max_tokens: 1 }),
        signal: AbortSignal.timeout(10000),
      });
      return res.ok
        ? { status: "valid", message: "OpenAI Key Valid! 🟣" }
        : { status: "invalid", message: `Invalid Key (HTTP ${res.status})` };
    }
    if (providerId === "anthropic") {
      // Anthropic blocks direct browser calls (no CORS) — same main-process proxy.
      const result = await window.cloakiq.anthropicApiCall(key, {
        model: selectedModel || "claude-haiku-4-5-20251001",
        max_tokens: 1,
        messages: [{ role: "user", content: "hi" }],
      });
      return result.ok
        ? { status: "valid", message: "Anthropic Key Valid! 🟠" }
        : { status: "invalid", message: `Invalid Key (HTTP ${result.status})` };
    }
    if (providerId === "grok") {
      const res = await fetch("https://api.x.ai/v1/chat/completions", {
        method: "POST",
        headers: { Authorization: `Bearer ${key}`, "Content-Type": "application/json" },
        body: JSON.stringify({ model: selectedModel || "grok-4.6", messages: [{ role: "user", content: "hi" }], max_tokens: 1 }),
        signal: AbortSignal.timeout(10000),
      });
      return res.ok
        ? { status: "valid", message: "Grok Key Valid! ⬛" }
        : { status: "invalid", message: `Invalid Key (HTTP ${res.status})` };
    }
    return { status: "invalid", message: "Unknown provider" };
  } catch (err: any) {
    return { status: "invalid", message: err?.message || "Network test failed" };
  }
}

export const ApiSetupPage: React.FC = () => {
  const { setAppScreen, settings } = useStore();
  const [deepgram, setDeepgram]     = useState(settings.deepgramApiKey || "");
  const [aiKeys, setAiKeys]         = useState<Record<string, string>>(() => {
    const k: Record<string, string> = {};
    AI_PROVIDERS.forEach(p => { k[p.id] = settings.apiKeys[p.id] || ""; });
    return k;
  });
  const [selModel, setSelModel]     = useState<Record<string, string>>(() => {
    const m: Record<string, string> = {};
    AI_PROVIDERS.forEach(p => {
      const current = p.id === settings.activeProvider && p.models.includes(settings.activeModel)
        ? settings.activeModel
        : p.models[0];
      // A provider whose model was never picked by hand shows the model Save
      // will use: its fastest measured standard-quality model.
      m[p.id] = settings.modelChosen?.[p.id]
        ? current
        : pickFastestGood(p.id, p.models, settings.modelSpeed, p.modelQuality) ?? current;
    });
    return m;
  });
  const [showKeys, setShowKeys]     = useState<Record<string, boolean>>({});
  const [activeProv, setActiveProv] = useState(settings.activeProvider);
  const [expanded, setExpanded]     = useState<string | null>(null);
  const [deepFocused, setDeepFocused] = useState(false);
  const [testStatus, setTestStatus] = useState<Record<string, { status: "idle" | "testing" | "valid" | "invalid"; message?: string }>>({});
  // Progress of the model timing that follows a successful key test.
  const [timing, setTiming] = useState<Record<string, string>>({});
  // The timing runs still in flight, so Save can wait for them.
  const timingRuns = useRef<Record<string, Promise<void>>>({});
  const [saving, setSaving] = useState(false);
  // The listening engine chosen here: Deepgram (a key) or TinyASR
  // (the free on-device model, downloaded by the panel when chosen).
  const [engine, setEngine] = useState<SpeechEngine>(settings.transcriptionEngine ?? "deepgram");
  const [tinyReady, setTinyReady] = useState(false);

  const hasDeepgram = !!deepgram.trim();
  const filledAI    = AI_PROVIDERS.filter(p => aiKeys[p.id]?.trim());
  const hasAnyAI    = filledAI.length > 0;
  const speechDone  = engine === "tinyasr" ? tinyReady : hasDeepgram;
  const canProceed  = speechDone && hasAnyAI;

  useEffect(() => {
    if (filledAI.length > 0 && !aiKeys[activeProv]?.trim()) setActiveProv(filledAI[0].id);
  }, [JSON.stringify(aiKeys)]);

  // Time a tiny prompt against every model of the provider and store the
  // first-token times in settings.modelSpeed. The labels in the picker and the
  // "fastest good" default both come from those measurements.
  const timeModels = (providerId: string, apiKey: string) => {
    const p = AI_PROVIDERS.find(x => x.id === providerId);
    if (!p) return;
    const run = (async () => {
      const { measured } = await timeProviderModels(p, apiKey, (text) =>
        setTiming(t => ({ ...t, [providerId]: text })),
      );
      applyFastestDefault(p, measured);
      // The dropdown shows what Save will use: the fastest measured
      // standard-quality model, unless one was picked by hand.
      if (!useStore.getState().settings.modelChosen?.[p.id]) {
        const fastest = pickFastestGood(p.id, p.models, measured, p.modelQuality);
        if (fastest) setSelModel(prev => ({ ...prev, [p.id]: fastest }));
      }
    })();
    timingRuns.current[providerId] = run;
    void run.finally(() => {
      if (timingRuns.current[providerId] === run) delete timingRuns.current[providerId];
    });
  };

  const handleTestKey = async (providerId: string, apiKey: string) => {
    if (!apiKey.trim()) {
      setTestStatus(prev => ({ ...prev, [providerId]: { status: "invalid", message: "Enter an API key first" } }));
      return;
    }
    setTestStatus(prev => ({ ...prev, [providerId]: { status: "testing" } }));
    const result = await testApiKey(providerId, apiKey, selModel[providerId]);
    setTestStatus(prev => ({ ...prev, [providerId]: result }));
    if (result.status === "valid" && AI_PROVIDERS.some(p => p.id === providerId)) timeModels(providerId, apiKey);
  };

  const handleSave = async () => {
    if (!canProceed || saving) return;
    setSaving(true);
    // Model timing runs in the background after a key test. Waiting for it
    // here is what makes the default the fastest measured model rather than
    // whichever model happens to be listed first.
    await Promise.allSettled(Object.values(timingRuns.current));
    const st = useStore.getState();
    const trimmedDeepgram = deepgram.trim();
    const updatedApiKeys = { ...st.settings.apiKeys };
    AI_PROVIDERS.forEach(p => {
      if (aiKeys[p.id]?.trim()) updatedApiKeys[p.id] = aiKeys[p.id].trim();
    });

    const activeP = AI_PROVIDERS.find(p => p.id === activeProv);
    let model = selModel[activeProv] || activeP?.models[0] || "";
    // Unless the user picked a model themselves, the default live model is
    // the fastest measured one that is still a standard-quality model.
    if (activeP && !st.settings.modelChosen?.[activeP.id]) {
      const fastest = pickFastestGood(activeP.id, activeP.models, st.settings.modelSpeed, activeP.modelQuality);
      if (fastest) model = fastest;
    }

    st.updateSettings({
      deepgramApiKey: trimmedDeepgram,
      transcriptionEngine: engine,
      apiKeys: updatedApiKeys,
      activeProvider: activeProv as any,
      activeModel: model,
      // Choosing a provider here re-activates it if it had been deactivated in Settings.
      disabledProviders: withoutDisabled(st.settings, activeProv),
    });

    window.cloakiq.saveSettings(useStore.getState().settings);
    setAppScreen("audio-setup");
  };

  const INK = "#15162b";
  const SUBTLE = "#6b7280";
  const BORDER = "#e8e8ee";
  const PANEL_BG = "#f7f7fa";

  return (
    <div
      className="h-screen w-full flex items-center justify-center px-3 py-2 overflow-y-auto"
      style={{ background: "transparent", pointerEvents: "none", userSelect: "none", fontFamily: "'Inter', -apple-system, sans-serif" }}
    >
      <motion.div
        initial={{ opacity: 0, scale: 0.97, y: 10 }}
        animate={{ opacity: 1, scale: 1, y: 0 }}
        transition={{ duration: 0.35, ease: [0.16, 1, 0.3, 1] }}
        className="w-full max-w-[320px] flex flex-col"
        style={{
          pointerEvents: "auto",
          background: "#ffffff",
          borderRadius: "20px",
          border: `1px solid ${BORDER}`,
          boxShadow: "0 20px 50px rgba(20,20,40,0.28), 0 2px 8px rgba(20,20,40,0.08)",
          overflow: "hidden",
        }}
      >
        {/* ── Header ── */}
        <div className="flex items-center justify-between px-3.5 py-2.5" style={{ WebkitAppRegion: "drag", borderBottom: `1px solid ${BORDER}` } as React.CSSProperties}>
          <div className="flex items-center gap-2">
            <span style={{ fontSize: "15px" }}>🔑</span>
            <div>
              <p className="text-[12px] font-bold leading-none" style={{ color: INK }}>API Setup</p>
              <div className="flex items-center gap-1 mt-1">
                {[1, 2, 3].map(i => (
                  <div key={i} className="h-1 rounded-full" style={{ width: i <= 2 ? "16px" : "8px", background: i <= 2 ? INK : "#e0e1e6" }} />
                ))}
                <span className="text-[7.5px] font-bold ml-1" style={{ color: SUBTLE }}>Step 2/3</span>
              </div>
            </div>
          </div>
          <button
            onClick={() => setAppScreen("interview-setup")}
            className="flex items-center gap-1 text-[9.5px] font-bold px-2.5 py-1.5 rounded-xl"
            style={{ background: PANEL_BG, border: `1px solid ${BORDER}`, color: SUBTLE, WebkitAppRegion: "no-drag" } as React.CSSProperties}
          >
            <svg width="8" height="8" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round"><path d="M19 12H5M12 5l-7 7 7 7"/></svg>
            Back
          </button>
        </div>

        {/* ── Progress checklist ── */}
        <div className="px-4 pt-3.5 pb-3">
          <div className="flex items-center gap-3">
            <div className="flex items-center gap-2 flex-1">
              <div
                className="w-6 h-6 rounded-full flex items-center justify-center text-[9px] font-black shrink-0"
                style={{ background: speechDone ? "#16a34a" : PANEL_BG, border: speechDone ? "none" : `1px solid ${BORDER}`, color: speechDone ? "#fff" : SUBTLE }}
              >{speechDone ? "✓" : "1"}</div>
              <span className="text-[9px] font-bold" style={{ color: speechDone ? "#16a34a" : SUBTLE }}>Listening</span>
            </div>
            <div className="flex-1 h-px rounded-full" style={{ background: BORDER }}>
              <div className="h-full rounded-full transition-all" style={{ width: speechDone && hasAnyAI ? "100%" : "0%", background: "#16a34a" }} />
            </div>
            <div className="flex items-center gap-2 flex-1 justify-end">
              <span className="text-[9px] font-bold" style={{ color: hasAnyAI ? "#16a34a" : SUBTLE }}>AI Provider</span>
              <div
                className="w-6 h-6 rounded-full flex items-center justify-center text-[9px] font-black shrink-0"
                style={{ background: hasAnyAI ? "#16a34a" : PANEL_BG, border: hasAnyAI ? "none" : `1px solid ${BORDER}`, color: hasAnyAI ? "#fff" : SUBTLE }}
              >{hasAnyAI ? "✓" : "2"}</div>
            </div>
          </div>
        </div>

        <div className="mx-4 h-px" style={{ background: BORDER }} />

        <p className="px-4 pt-2 text-[8.5px] font-medium leading-snug" style={{ color: SUBTLE }}>
          🔒 Keys stay on this device and are only ever sent to the provider they belong to.
        </p>

        {/* 55vh minus the note line above, so the card keeps its height */}
        <div className="px-3.5 pt-3 pb-2 flex flex-col gap-3 max-h-[calc(55vh-32px)] overflow-y-auto" style={{ scrollbarWidth: "none" }}>

          {/* ── Listening: Deepgram, or TinyASR on this computer ── */}
          <div className="flex flex-col gap-1.5">
            <label className="text-[8px] font-black uppercase tracking-[0.12em] flex items-center gap-1.5" style={{ color: SUBTLE }}>
              🎙️ Listening
            </label>
            <TinyAsrPanel
              engine={engine}
              onEngineChange={setEngine}
              language={settings.tinyasrLanguage ?? ""}
              onReadyChange={setTinyReady}
            />
          </div>

          <div className="h-px" style={{ background: BORDER }} />

          {/* ── Deepgram ── */}
          <div className="flex flex-col gap-1.5">
            <div className="flex items-center justify-between">
              <label className="text-[8px] font-black uppercase tracking-[0.12em] flex items-center gap-1.5" style={{ color: SUBTLE }}>
                🎙️ Deepgram
                {engine === "deepgram" && <span className="px-1.5 py-0.5 rounded-full text-[7px] font-black" style={{ background: "#fef2f2", color: "#dc2626" }}>REQUIRED</span>}
              </label>
              <button onClick={() => window.cloakiq.openExternal("https://console.deepgram.com/signup")} className="text-[8.5px] font-bold" style={{ color: INK }}>Get Free Key ↗</button>
            </div>
            <div className="relative">
              <input
                type={showKeys["deepgram"] ? "text" : "password"}
                value={deepgram} onChange={e => setDeepgram(e.target.value)}
                onFocus={() => setDeepFocused(true)}
                onBlur={() => setDeepFocused(false)}
                placeholder="Paste Deepgram API key…"
                className="w-full rounded-xl text-[11px] font-mono focus:outline-none transition-all"
                style={{
                  padding: "9px 36px 9px 12px",
                  background: PANEL_BG,
                  border: hasDeepgram ? "1px solid #86efac" : deepFocused ? `1px solid ${INK}` : `1px solid ${BORDER}`,
                  color: INK,
                }}
              />
              <button
                onClick={() => setShowKeys(s => ({ ...s, deepgram: !s["deepgram"] }))}
                className="absolute right-3 top-1/2 -translate-y-1/2 text-[11px] opacity-50 hover:opacity-90"
              >{showKeys["deepgram"] ? "🙈" : "👁"}</button>
            </div>

            <div className="flex items-center justify-between mt-0.5">
              <button
                type="button"
                onClick={() => handleTestKey("deepgram", deepgram)}
                disabled={!hasDeepgram || testStatus["deepgram"]?.status === "testing"}
                className="text-[8.5px] font-extrabold px-2.5 py-1 rounded-lg"
                style={{ background: INK, color: "#fff", opacity: !hasDeepgram ? 0.4 : 1 }}
              >
                {testStatus["deepgram"]?.status === "testing" ? "🔄 Testing..." : "⚡ Test Key"}
              </button>
              {testStatus["deepgram"]?.message && (
                <span className="text-[8px] font-bold" style={{ color: testStatus["deepgram"]?.status === "valid" ? "#16a34a" : "#dc2626" }}>
                  {testStatus["deepgram"]?.message}
                </span>
              )}
            </div>
          </div>

          <div className="h-px" style={{ background: BORDER }} />

          {/* ── AI Providers ── */}
          <div className="flex flex-col gap-2">
            <div className="flex items-center justify-between">
              <label className="text-[8px] font-black uppercase tracking-[0.12em]" style={{ color: SUBTLE }}>🤖 AI Provider</label>
              <span className="text-[8.5px] font-bold" style={{ color: hasAnyAI ? "#16a34a" : SUBTLE }}>{filledAI.length}/{AI_PROVIDERS.length} added</span>
            </div>

            <div className="flex flex-col gap-2">
              {AI_PROVIDERS.map(p => {
                const hasKey   = !!aiKeys[p.id]?.trim();
                const isActive = activeProv === p.id;
                const isOpen   = expanded === p.id;

                return (
                  <div key={p.id} className="rounded-xl overflow-hidden" style={{ background: isActive && hasKey ? "#f0f0fb" : PANEL_BG, border: `1px solid ${isActive && hasKey ? "#c7c9f0" : BORDER}` }}>
                    <div className="flex items-center gap-2 px-3 py-2.5">
                      <span className="text-[14px] shrink-0">{p.icon}</span>
                      <span className="text-[11px] font-bold flex-1" style={{ color: INK }}>{p.label}</span>
                      <span className="text-[7px] font-black px-1.5 py-0.5 rounded-full shrink-0" style={{ background: PANEL_BG, border: `1px solid ${BORDER}`, color: SUBTLE }}>{p.badge}</span>
                      {hasKey && <span className="text-[9px] font-black shrink-0" style={{ color: "#16a34a" }}>✓</span>}
                      {hasKey && (
                        <button
                          onClick={() => setActiveProv(p.id)}
                          className="text-[8px] font-black px-2 py-0.5 rounded-full uppercase shrink-0"
                          style={{ background: isActive ? INK : "#fff", border: `1px solid ${isActive ? INK : BORDER}`, color: isActive ? "#fff" : SUBTLE }}
                        >{isActive ? "Active" : "Use"}</button>
                      )}
                      <button onClick={() => window.cloakiq.openExternal(p.url)} className="text-[10px] shrink-0 opacity-50" style={{ color: INK }}>↗</button>
                      <button onClick={() => setExpanded(isOpen ? null : p.id)} className="text-[9px] shrink-0" style={{ color: SUBTLE, transform: isOpen ? "rotate(180deg)" : "none" }}>▼</button>
                    </div>

                    {isOpen && (
                      <motion.div
                        initial={{ opacity: 0, height: 0 }} animate={{ opacity: 1, height: "auto" }}
                        className="px-3 pb-3 flex flex-col gap-2"
                        style={{ borderTop: `1px solid ${BORDER}` }}
                      >
                        <div className="relative mt-2.5">
                          <input
                            type={showKeys[p.id] ? "text" : "password"}
                            value={aiKeys[p.id] || ""}
                            onChange={e => setAiKeys(k => ({ ...k, [p.id]: e.target.value }))}
                            placeholder={p.ph}
                            className="w-full rounded-lg text-[10px] font-mono focus:outline-none transition-all"
                            style={{ padding: "8px 32px 8px 10px", background: "#fff", border: hasKey ? "1px solid #86efac" : `1px solid ${BORDER}`, color: INK }}
                          />
                          <button
                            onClick={() => setShowKeys(s => ({ ...s, [p.id]: !s[p.id] }))}
                            className="absolute right-3 top-1/2 -translate-y-1/2 text-[10px] opacity-50 hover:opacity-90"
                          >{showKeys[p.id] ? "🙈" : "👁"}</button>
                        </div>

                        {hasKey && (
                          <select
                            value={selModel[p.id] || p.models[0]}
                            onChange={e => {
                              const m = e.target.value;
                              setSelModel(prev => ({ ...prev, [p.id]: m }));
                              // Remember that this provider's model was chosen
                              // by hand, so the fastest-good default leaves it alone.
                              markModelChosen(p);
                            }}
                            className="w-full text-[9.5px] font-semibold rounded-lg px-2 py-1.5 focus:outline-none cursor-pointer"
                            style={{ background: "#fff", border: `1px solid ${BORDER}`, color: INK }}
                          >
                            {/* Three speed bands once something has been measured. */}
                            {(hasMeasurements(settings.modelSpeed, p.id, p.models)
                              ? groupModelsByTier(p.models, p.modelQuality, settings.modelSpeed, p.id)
                              : [{ label: "", models: p.models }]
                            ).map(group => (
                              <optgroup key={group.label || "all"} label={group.label}>
                                {group.models.map(m => {
                                  const ms = getModelSpeed(settings.modelSpeed, p.id, m);
                                  return <option key={m} value={m}>{p.modelLabels[m] || m}{ms === null ? "" : ` · ${speedLabel(ms)}`}</option>;
                                })}
                              </optgroup>
                            ))}
                          </select>
                        )}

                        <div className="flex items-center justify-between mt-1 pt-1" style={{ borderTop: `1px solid ${BORDER}` }}>
                          <button
                            type="button"
                            onClick={() => handleTestKey(p.id, aiKeys[p.id] || "")}
                            disabled={!hasKey || testStatus[p.id]?.status === "testing"}
                            className="text-[8.5px] font-extrabold px-2.5 py-1 rounded-lg"
                            style={{ background: INK, color: "#fff", opacity: !hasKey ? 0.4 : 1 }}
                          >
                            {testStatus[p.id]?.status === "testing" ? "🔄 Testing..." : "⚡ Test Key"}
                          </button>
                          {testStatus[p.id]?.message && (
                            <span className="text-[8px] font-bold truncate max-w-[170px]" style={{ color: testStatus[p.id]?.status === "valid" ? "#16a34a" : "#dc2626" }}>
                              {testStatus[p.id]?.message}
                            </span>
                          )}
                        </div>
                        {timing[p.id] && (
                          <p className="text-[8px] font-bold mt-1" style={{ color: SUBTLE }}>⏱ {timing[p.id]}</p>
                        )}
                      </motion.div>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        </div>

        {/* ── Footer ── */}
        <div className="px-3.5 pb-3.5 pt-2.5" style={{ borderTop: `1px solid ${BORDER}` }}>
          <motion.button
            whileHover={canProceed ? { scale: 1.015 } : {}}
            whileTap={canProceed ? { scale: 0.98 } : {}}
            onClick={handleSave} disabled={!canProceed}
            className="w-full py-3 rounded-full text-[12.5px] font-bold flex items-center justify-center gap-2"
            style={{ background: canProceed ? INK : PANEL_BG, color: canProceed ? "#fff" : SUBTLE, border: canProceed ? "none" : `1px solid ${BORDER}`, cursor: canProceed ? "pointer" : "not-allowed" }}
          >
            <span className="text-[13px]">{canProceed ? "🎙️" : "🔒"}</span>
            <span>{!canProceed ? "Complete required fields" : saving ? "Finishing model timing…" : "Save & Continue →"}</span>
          </motion.button>
        </div>
      </motion.div>
    </div>
  );
};
