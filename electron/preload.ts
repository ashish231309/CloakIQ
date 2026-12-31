import { contextBridge, ipcRenderer } from "electron";

contextBridge.exposeInMainWorld("cloakiq", {
  // Open URL in system browser (Chrome etc)
  openExternal: (url: string): void => ipcRenderer.send("cloakiq:open-external", url),

  // Mouse capture. The renderer decides whether the window should take the
  // mouse — the pointer is over something the window draws — and the main
  // process applies it.
  setMouseCapture: (capture: boolean): void => ipcRenderer.send("cloakiq:mouse-state", capture),
  // Where the pointer is, a few times a second, so that decision never goes stale.
  onPointer: (cb: (pointer: { inside: boolean; x: number; y: number; captured: boolean }) => void): (() => void) => {
    const listener = (_: any, pointer: { inside: boolean; x: number; y: number; captured: boolean }): void => cb(pointer);
    ipcRenderer.on("cloakiq:pointer", listener);
    return () => ipcRenderer.removeListener("cloakiq:pointer", listener);
  },

  // Window control
  hide: (): void => ipcRenderer.send("cloakiq:hide"),
  show: (): void => ipcRenderer.send("cloakiq:show"),
  quit: (): void => ipcRenderer.send("cloakiq:quit"),
  getVersion: (): string => ipcRenderer.sendSync("cloakiq:get-version"),
  onShow: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:show", listener);
    return () => ipcRenderer.removeListener("cloakiq:show", listener);
  },

  // Capture
  captureFullscreen: (): Promise<string> =>
    ipcRenderer.invoke("cloakiq:capture-fullscreen"),

  // Settings persistence
  getSettings: (): Promise<any> => ipcRenderer.invoke("cloakiq:get-settings"),
  saveSettings: (settings: any): Promise<void> =>
    ipcRenderer.invoke("cloakiq:save-settings", settings),

  // Window size (drag handles in the overlay)
  setSize: (width: number, height: number): void => ipcRenderer.send("cloakiq:set-size", { width, height }),

  // Opacity control
  setOpacity: (value: number): void => ipcRenderer.send("cloakiq:set-opacity", value),

  // History persistence
  getHistory: (): Promise<any[]> => ipcRenderer.invoke("cloakiq:get-history"),
  saveHistory: (history: any[]): Promise<void> =>
    ipcRenderer.invoke("cloakiq:save-history", history),

  // Transcript export (writes to Downloads, no native dialog)
  exportTranscript: (fileName: string, content: string): Promise<{ ok: boolean; path?: string; error?: string }> =>
    ipcRenderer.invoke("cloakiq:export-transcript", { fileName, content }),

  // Meeting detection and the audio-ready gate.
  getAudioReady: (): Promise<boolean> => ipcRenderer.invoke("cloakiq:audio-ready"),
  onAudioReady: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:audio-ready", listener);
    return () => ipcRenderer.removeListener("cloakiq:audio-ready", listener);
  },
  onMeetingDetected: (cb: (meeting: { app: string; id: string; audioReady: boolean }) => void): (() => void) => {
    const listener = (_: any, meeting: { app: string; id: string; audioReady: boolean }): void => cb(meeting);
    ipcRenderer.on("cloakiq:meeting-detected", listener);
    return () => ipcRenderer.removeListener("cloakiq:meeting-detected", listener);
  },
  onMeetingEnded: (cb: (meeting: { app: string; id: string }) => void): (() => void) => {
    const listener = (_: any, meeting: { app: string; id: string }): void => cb(meeting);
    ipcRenderer.on("cloakiq:meeting-ended", listener);
    return () => ipcRenderer.removeListener("cloakiq:meeting-ended", listener);
  },

  // The stealth read-back: what Windows reports for the overlay window.
  getStealthStatus: (): Promise<any> => ipcRenderer.invoke("cloakiq:stealth-status"),
  onStealthStatus: (cb: (status: any) => void): (() => void) => {
    const listener = (_: any, status: any): void => cb(status);
    ipcRenderer.on("cloakiq:stealth-status", listener);
    return () => ipcRenderer.removeListener("cloakiq:stealth-status", listener);
  },

  // Profile persistence
  getSavedProfile: (): Promise<any> => ipcRenderer.invoke("cloakiq:get-saved-profile"),
  saveProfile: (profile: any): Promise<void> =>
    ipcRenderer.invoke("cloakiq:save-profile", profile),


  getPendingHotkeyConflict: (): Promise<string[] | null> =>
    ipcRenderer.invoke("cloakiq:get-pending-hotkey-conflict"),
  onHotkeyConflict: (cb: (failed: string[]) => void): (() => void) => {
    const listener = (_: any, failed: string[]): void => cb(failed);
    ipcRenderer.on("cloakiq:hotkey-conflict", listener);
    return () => ipcRenderer.removeListener("cloakiq:hotkey-conflict", listener);
  },


  onScreenshot: (cb: (b64: string) => void): (() => void) => {
    const listener = (_: any, b64: string): void => cb(b64);
    ipcRenderer.on("cloakiq:screenshot", listener);
    return () => ipcRenderer.removeListener("cloakiq:screenshot", listener);
  },

  onSolve: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:solve", listener);
    return () => ipcRenderer.removeListener("cloakiq:solve", listener);
  },

  onCaptureError: (cb: (message: string) => void): (() => void) => {
    const listener = (_: any, message: string): void => cb(message);
    ipcRenderer.on("cloakiq:capture-error", listener);
    return () => ipcRenderer.removeListener("cloakiq:capture-error", listener);
  },

  onStartOver: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:start-over", listener);
    return () => ipcRenderer.removeListener("cloakiq:start-over", listener);
  },

  onNextQuestion: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:next-question", listener);
    return () => ipcRenderer.removeListener("cloakiq:next-question", listener);
  },

  onManualSend: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:manual-send", listener);
    return () => ipcRenderer.removeListener("cloakiq:manual-send", listener);
  },

  onPrevQuestion: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:prev-question", listener);
    return () => ipcRenderer.removeListener("cloakiq:prev-question", listener);
  },

  onNextQuestionPage: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:next-question-page", listener);
    return () => ipcRenderer.removeListener("cloakiq:next-question-page", listener);
  },

  // NVIDIA API proxy
  nvidiaApiCall: (apiKey: string, body: any): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:nvidia-api-call", { apiKey, body }),
  nvidiaTestKey: (apiKey: string): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:nvidia-test-key", { apiKey }),

  // Anthropic API proxy
  anthropicApiCall: (apiKey: string, body: any): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:anthropic-api-call", { apiKey, body }),

  // Requesty / Cohere API proxies (same CORS bypass as NVIDIA above)
  requestyApiCall: (apiKey: string, body: any): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:requesty-api-call", { apiKey, body }),
  cohereApiCall: (apiKey: string, body: any): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:cohere-api-call", { apiKey, body }),
  huggingfaceApiCall: (apiKey: string, body: any): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:huggingface-api-call", { apiKey, body }),
  huggingfaceTestKey: (apiKey: string): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:huggingface-test-key", { apiKey }),

  // TinyASR on-device transcription (see electron/tinyasr.ts)
  tinyasrStatus: (language: string): Promise<any> =>
    ipcRenderer.invoke("cloakiq:tinyasr-status", language),
  tinyasrDownload: (language: string): Promise<any> =>
    ipcRenderer.invoke("cloakiq:tinyasr-download", language),
  tinyasrDelete: (): Promise<void> => ipcRenderer.invoke("cloakiq:tinyasr-delete"),
  tinyasrStart: (opts: { language: string }): Promise<{ ok: boolean; error?: string }> =>
    ipcRenderer.invoke("cloakiq:tinyasr-start", opts),
  tinyasrPush: (data: Uint8Array): void => ipcRenderer.send("cloakiq:tinyasr-push", data),
  tinyasrFinalize: (): void => ipcRenderer.send("cloakiq:tinyasr-finalize"),
  tinyasrStop: (): void => ipcRenderer.send("cloakiq:tinyasr-stop"),
  onTinyasrMessage: (cb: (line: string) => void): (() => void) => {
    const listener = (_: any, line: string): void => cb(line);
    ipcRenderer.on("cloakiq:tinyasr-message", listener);
    return () => ipcRenderer.removeListener("cloakiq:tinyasr-message", listener);
  },
  onTinyasrClosed: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:tinyasr-closed", listener);
    return () => ipcRenderer.removeListener("cloakiq:tinyasr-closed", listener);
  },
  onTinyasrDownload: (cb: (state: any) => void): (() => void) => {
    const listener = (_: any, state: any): void => cb(state);
    ipcRenderer.on("cloakiq:tinyasr-download", listener);
    return () => ipcRenderer.removeListener("cloakiq:tinyasr-download", listener);
  },

  // Keyboard shortcuts
  getShortcuts: (): Promise<Record<string, string>> => ipcRenderer.invoke("cloakiq:get-shortcuts"),
  updateShortcuts: (bindings: Record<string, string>): Promise<{ ok: boolean; failed: string[] }> =>
    ipcRenderer.invoke("cloakiq:update-shortcuts", bindings),
  resetShortcuts: (): Promise<{ ok: boolean; failed: string[] }> =>
    ipcRenderer.invoke("cloakiq:reset-shortcuts"),
});
