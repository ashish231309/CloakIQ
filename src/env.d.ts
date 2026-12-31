/// <reference types="vite/client" />

interface ImportMetaEnv {
  readonly VITE_GROQ_API_KEY: string;
  readonly VITE_GEMINI_API_KEY: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}

/** What the main process read back from Windows. */
interface StealthStatus {
  supported: boolean;
  contentProtection: boolean;
  affinity: number | null;
  verified: boolean;
  state: "verified" | "unverified" | "unreadable" | "unsupported";
  detail: string;
  checkedAt: number;
}

interface Window {
  cloakiq: {
    openExternal: (url: string) => void;
    /** The window takes the mouse (true) or lets clicks fall through it (false). */
    setMouseCapture: (capture: boolean) => void;
    /** Where the pointer is, reported by the main process several times a second. */
    onPointer: (cb: (pointer: { inside: boolean; x: number; y: number; captured: boolean }) => void) => () => void;
    hide: () => void;
    show: () => void;
    quit: () => void;
    getVersion: () => string;
    onShow: (cb: () => void) => () => void;
    captureFullscreen: () => Promise<string>;
    getSettings: () => Promise<any>;
    saveSettings: (settings: any) => Promise<void>;
    setOpacity: (value: number) => void;
    setSize: (width: number, height: number) => void;
    getHistory: () => Promise<any[]>;
    saveHistory: (history: any[]) => Promise<void>;
    exportTranscript: (fileName: string, content: string) => Promise<{ ok: boolean; path?: string; error?: string }>;
    /** True once the main process has warmed the screen source. */
    getAudioReady: () => Promise<boolean>;
    onAudioReady: (cb: () => void) => () => void;
    onMeetingDetected: (cb: (meeting: { app: string; id: string; audioReady: boolean }) => void) => () => void;
    onMeetingEnded: (cb: (meeting: { app: string; id: string }) => void) => () => void;
    /** The most recent stealth read-back; null until the first check. */
    getStealthStatus: () => Promise<StealthStatus | null>;
    onStealthStatus: (cb: (status: StealthStatus) => void) => () => void;
    getSavedProfile: () => Promise<any>;
    saveProfile: (profile: any) => Promise<void>;
    getPendingHotkeyConflict: () => Promise<string[] | null>;
    onHotkeyConflict: (cb: (failed: string[]) => void) => () => void;
    onScreenshot: (cb: (b64: string) => void) => () => void;
    onSolve: (cb: () => void) => () => void;
    onCaptureError: (cb: (message: string) => void) => () => void;
    onStartOver: (cb: () => void) => () => void;
    onNextQuestion: (cb: () => void) => () => void;
    onManualSend: (cb: () => void) => () => void;
    onPrevQuestion: (cb: () => void) => () => void;
    onNextQuestionPage: (cb: () => void) => () => void;
    nvidiaApiCall: (apiKey: string, body: any) => Promise<{ ok: boolean; status: number; data: string }>;
    nvidiaTestKey: (apiKey: string) => Promise<{ ok: boolean; status: number; data: string }>;
    anthropicApiCall: (apiKey: string, body: any) => Promise<{ ok: boolean; status: number; data: string }>;
    requestyApiCall: (apiKey: string, body: any) => Promise<{ ok: boolean; status: number; data: string }>;
    cohereApiCall: (apiKey: string, body: any) => Promise<{ ok: boolean; status: number; data: string }>;
    huggingfaceApiCall: (apiKey: string, body: any) => Promise<{ ok: boolean; status: number; data: string }>;
    huggingfaceTestKey: (apiKey: string) => Promise<{ ok: boolean; status: number; data: string }>;
    // TinyASR on-device transcription (see electron/tinyasr.ts and
    // src/lib/tinyasr.ts for the status/download shapes).
    tinyasrStatus: (language: string) => Promise<{
      language: string;
      pack: string | null;
      label: string | null;
      known: boolean;
      ready: boolean;
      bytes: number;
      packs: Array<{ pack: string; label: string; bytes: number }>;
    }>;
    tinyasrDownload: (language: string) => Promise<{
      received: number;
      done: boolean;
      active: boolean;
      error: string | null;
    }>;
    tinyasrDelete: () => Promise<void>;
    tinyasrStart: (opts: { language: string }) => Promise<{ ok: boolean; error?: string }>;
    tinyasrPush: (data: Uint8Array) => void;
    tinyasrFinalize: () => void;
    tinyasrStop: () => void;
    onTinyasrMessage: (cb: (line: string) => void) => () => void;
    onTinyasrClosed: (cb: () => void) => () => void;
    onTinyasrDownload: (
      cb: (state: { received: number; done: boolean; active: boolean; error: string | null }) => void,
    ) => () => void;
    getShortcuts: () => Promise<Record<string, string>>;
    updateShortcuts: (bindings: Record<string, string>) => Promise<{ ok: boolean; failed: string[] }>;
    resetShortcuts: () => Promise<{ ok: boolean; failed: string[] }>;
  };
}
