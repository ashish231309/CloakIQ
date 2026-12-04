import { contextBridge, ipcRenderer } from "electron";

contextBridge.exposeInMainWorld("cloakiq", {
  // Open URL in system browser (Chrome etc)
  openExternal: (url: string): void => ipcRenderer.send("cloakiq:open-external", url),

  // System Audio source fetcher
  getDesktopSources: (): Promise<{id: string, name: string}[]> =>
    ipcRenderer.invoke("cloakiq:get-desktop-sources"),

  // Mouse click-through control
  enableMouse: (): void => ipcRenderer.send("cloakiq:enable-mouse"),
  disableMouse: (): void => ipcRenderer.send("cloakiq:disable-mouse"),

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

  // Auto updater
  onUpdateAvailable: (cb: (version: string) => void): (() => void) => {
    const listener = (_: any, version: string): void => cb(version);
    ipcRenderer.on("cloakiq:update-available", listener);
    return () => ipcRenderer.removeListener("cloakiq:update-available", listener);
  },
  onUpdateProgress: (cb: (percent: number) => void): (() => void) => {
    const listener = (_: any, percent: number): void => cb(percent);
    ipcRenderer.on("cloakiq:update-progress", listener);
    return () => ipcRenderer.removeListener("cloakiq:update-progress", listener);
  },
  onUpdateDownloaded: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:update-downloaded", listener);
    return () => ipcRenderer.removeListener("cloakiq:update-downloaded", listener);
  },
  onUpdateNotAvailable: (cb: () => void): (() => void) => {
    const listener = (): void => cb();
    ipcRenderer.on("cloakiq:update-not-available", listener);
    return () => ipcRenderer.removeListener("cloakiq:update-not-available", listener);
  },
  onUpdateError: (cb: (msg: string) => void): (() => void) => {
    const listener = (_: any, msg: string): void => cb(msg);
    ipcRenderer.on("cloakiq:update-error", listener);
    return () => ipcRenderer.removeListener("cloakiq:update-error", listener);
  },
  downloadUpdate: (): void => ipcRenderer.send("cloakiq:download-update"),
  installUpdate: (): void => ipcRenderer.send("cloakiq:install-update"),
  checkForUpdates: (): void => ipcRenderer.send("cloakiq:check-update"),

  // NVIDIA API proxy
  nvidiaApiCall: (apiKey: string, body: any): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:nvidia-api-call", { apiKey, body }),
  nvidiaTestKey: (apiKey: string): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:nvidia-test-key", { apiKey }),

  // Anthropic API proxy
  anthropicApiCall: (apiKey: string, body: any): Promise<{ ok: boolean; status: number; data: string }> =>
    ipcRenderer.invoke("cloakiq:anthropic-api-call", { apiKey, body }),

  // Keyboard shortcuts
  getShortcuts: (): Promise<Record<string, string>> => ipcRenderer.invoke("cloakiq:get-shortcuts"),
  updateShortcuts: (bindings: Record<string, string>): Promise<{ ok: boolean; failed: string[] }> =>
    ipcRenderer.invoke("cloakiq:update-shortcuts", bindings),
  resetShortcuts: (): Promise<{ ok: boolean; failed: string[] }> =>
    ipcRenderer.invoke("cloakiq:reset-shortcuts"),
});
