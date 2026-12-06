/// <reference types="vite/client" />

interface ImportMetaEnv {
  readonly VITE_GROQ_API_KEY: string;
  readonly VITE_GEMINI_API_KEY: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}

interface Window {
  cloakiq: {
    openExternal: (url: string) => void;
    enableMouse: () => void;
    disableMouse: () => void;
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
    getShortcuts: () => Promise<Record<string, string>>;
    updateShortcuts: (bindings: Record<string, string>) => Promise<{ ok: boolean; failed: string[] }>;
    resetShortcuts: () => Promise<{ ok: boolean; failed: string[] }>;
  };
}
