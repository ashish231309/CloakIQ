import { app, BrowserWindow, Tray, Menu, nativeImage, screen, ipcMain, desktopCapturer, shell, protocol } from "electron";
import { TRAY_ICON_16, TRAY_ICON_32 } from "./trayIcon";
import path from "path";
import { registerHotkeys, unregisterHotkeys, type ShortcutAction } from "./hotkeys";
import { registerIpcHandlers, getStoredShortcuts, getStoredWindowSize, setStoredWindowSize } from "./ipc";
import { DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE, setWindowSize } from "./windowSize";
import { setMouseCapture, watchPointer } from "./mouseCapture";
import { hideFromTaskbar } from "./taskbar";
import { applyStealthMode, removeStealthMode, safeguardVisibility, verifyStealthMode } from "./stealth";
import { captureFullScreen } from "./capture";
import { startMeetingDetection, type MeetingApp } from "./meetingDetect";

// Last-resort backstop: an unhandled error (a stray EADDRINUSE, a destroyed-window
// call, a rejected promise) is fatal to the whole app by default with zero
// log/diagnostic. This doesn't fix the underlying bugs (each specific one is
// handled at its source elsewhere), it just makes sure an unforeseen one logs
// and survives instead of silently killing the app.
process.on("uncaughtException", (err) => {
  console.error("[CloakIQ] Uncaught exception (recovered):", err);
});
process.on("unhandledRejection", (reason) => {
  console.error("[CloakIQ] Unhandled rejection (recovered):", reason);
});

let mainWindow: BrowserWindow | null = null;
let tray: Tray | null = null;


// Same race as pendingAuthToken above, for a different event: registerHotkeys()
// runs right after createMainWindow(), well before the renderer's React app has
// mounted a listener — so a live webContents.send() here can be lost too.
let pendingHotkeyConflict: ShortcutAction[] | null = null;


// Populated by warmScreenSource() well before the user ever enables audio, so the
// live setDisplayMediaRequestHandler below almost always hits the cache instead of
// running the remove-stealth -> enumerate -> reapply-after-800ms dance while the
// user may already be mid screen-share (that live dance was the "overlay briefly
// visible in Google Meet" leak). Kept at module scope so both the pre-warm call and
// the request handler share the same cache.
let cachedScreenSource: Electron.DesktopCapturerSource | null = null;
// True once the screen source has been enumerated (and the exclusion
// restored). Only then may the renderer start listening on its own.
let audioReady = false;
let currentMeeting: MeetingApp | null = null;

function markAudioReady(): void {
  if (audioReady) return;
  audioReady = true;
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send("cloakiq:audio-ready");
  }
}
let screenSourceWarmupPromise: Promise<void> | null = null;
// Distinguishes "never attempted" from "attempted, genuinely came back empty"
// — cachedScreenSource alone can't tell those apart (a resolved-but-empty
// getSources() call sets it to null via .then, identical to the .catch path).
// Without this, every later live getDisplayMedia() call (i.e. every audio
// enable/re-enable, possibly mid screen-share) would re-run the risky
// remove-stealth -> enumerate -> reapply-after-800ms dance forever whenever
// the very first attempt happened to return zero sources — a real, observed
// possibility right after launch before display/GPU state has settled.
let screenSourceWarmupAttempted = false;

function warmScreenSource(): Promise<void> {
  if (cachedScreenSource) return Promise.resolve();
  if (screenSourceWarmupPromise) return screenSourceWarmupPromise;

  if (screenSourceWarmupAttempted) {
    // Already tried the stealth-removing dance once this session and it came
    // back empty. Don't repeat it live — that's the leak. Best-effort retry
    // the enumeration alone (no stealth touched) so a transient failure can
    // still self-heal by the next call, without ever risking a live capture
    // window during an actual screen share.
    desktopCapturer.getSources({ types: ["screen"] })
      .then((sources) => {
        if (!sources[0]) return;
        cachedScreenSource = sources[0];
        markAudioReady();
      })
      .catch(() => {});
    return Promise.resolve();
  }

  // desktopCapturer.getSources() runs a Windows desktop-duplication capture session.
  // If our own window is WDA_EXCLUDEFROMCAPTURE at that exact moment, Windows' DWM
  // can stop compositing that window to the real screen too (not just to capture
  // streams) — the whole app, TopBar included, goes invisible on the user's own
  // monitor. Drop the exclusion for the duration of the enumeration, then restore
  // it once the capture session has actually torn down. This whole dance runs at
  // most ONCE per app session — see screenSourceWarmupAttempted above.
  if (mainWindow) removeStealthMode(mainWindow);
  screenSourceWarmupPromise = desktopCapturer
    .getSources({ types: ["screen"] })
    .then((sources) => {
      cachedScreenSource = sources[0] ?? null;
      if (cachedScreenSource) markAudioReady();
    })
    .catch(() => {
      cachedScreenSource = null;
    })
    .finally(() => {
      screenSourceWarmupAttempted = true;
      // Reapplying immediately can retrigger the same glitch — give the capture
      // session's teardown a moment to finish first.
      setTimeout(() => { if (mainWindow) applyStealthMode(mainWindow); }, 800);
      screenSourceWarmupPromise = null;
    });
  return screenSourceWarmupPromise;
}

// Read Windows' flag back and tell the renderer. The read-back never
// switches stealth off; all it can do is apply the flag once more, once.
function reportStealth(win: BrowserWindow): void {
  if (!mainWindow || mainWindow.isDestroyed()) return;
  try {
    mainWindow.webContents.send("cloakiq:stealth-status", verifyStealthMode(win));
  } catch {
    // Best-effort: a window that is going away can refuse the send.
  }
}

function enforceStealthOnWindow(win: BrowserWindow): void {
  if (!app.isPackaged) return;
  const onSurface = (): void => { applyStealthMode(win); safeguardVisibility(win); reportStealth(win); };
  win.on("show", onSurface);
  win.on("focus", onSurface);
  win.on("restore", onSurface);
}

// The shell adds a taskbar button a moment after the window is shown, so the
// request to remove it is repeated a couple of times after every show.
function keepOffTaskbar(win: BrowserWindow): void {
  hideFromTaskbar(win);
  setTimeout(() => hideFromTaskbar(win), 250);
  setTimeout(() => hideFromTaskbar(win), 1000);
}

// While the overlay is visible, confirm every 30 seconds that Windows
// still has the exclusion on the window, and that the shell has not put the
// window back on the taskbar (it does when the taskbar itself restarts).
setInterval(() => {
  if (mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible()) {
    hideFromTaskbar(mainWindow);
    reportStealth(mainWindow);
  }
}, 30000);

// Watch for meeting apps and tell the renderer when one starts or ends.
// The renderer decides what to do (prompt, auto-start, offer to stop).
function startMeetingWatch(): void {
  if (process.platform !== "win32") return;
  const stop = startMeetingDetection({
    onChange: (apps) => {
      const next = apps[0] ?? null;
      const previous = currentMeeting;
      currentMeeting = next;
      if (!mainWindow || mainWindow.isDestroyed()) return;
      if (next && next.id !== previous?.id) {
        mainWindow.webContents.send("cloakiq:meeting-detected", { app: next.name, id: next.id, audioReady });
      } else if (!next && previous) {
        mainWindow.webContents.send("cloakiq:meeting-ended", { app: previous.name, id: previous.id });
      }
    },
    // A failed listing just means this round is skipped.
    onError: () => {},
  });
  app.on("before-quit", stop);
}

function createMainWindow(): BrowserWindow {
  const primary = screen.getPrimaryDisplay().workAreaSize;

  Menu.setApplicationMenu(null);

  // Start at the size the user last left the overlay at — unless that was on a
  // bigger monitor than this one, in which case fit the screen we are on.
  const saved = getStoredWindowSize() ?? DEFAULT_WINDOW_SIZE;
  const startSize = {
    width: Math.min(saved.width, Math.max(MIN_WINDOW_SIZE.width, primary.width - 40)),
    height: Math.min(saved.height, Math.max(MIN_WINDOW_SIZE.height, primary.height - 40)),
  };

  const win = new BrowserWindow({
    width: startSize.width,
    height: startSize.height,
    minWidth: MIN_WINDOW_SIZE.width,
    minHeight: MIN_WINDOW_SIZE.height,
    x: Math.floor((primary.width - startSize.width) / 2),
    y: 80,
    transparent: true,
    frame: false,
    alwaysOnTop: true,
    // A tool window is never given a taskbar button and never appears in
    // Alt+Tab. `skipTaskbar` alone is not enough on Windows — see taskbar.ts.
    ...(process.platform === "win32" ? { type: "toolbar" as const } : {}),
    skipTaskbar: true,
    hasShadow: false,
    resizable: true,
    show: false,
    backgroundColor: "#00000000",
    webPreferences: {
      preload: path.join(__dirname, "../preload/index.js"),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: false,
    },
  });

  win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true });
  win.setAlwaysOnTop(true, "screen-saver");
  setMouseCapture(win, true);
  win.on("show", () => keepOffTaskbar(win));
  win.on("restore", () => keepOffTaskbar(win));

  // A resize can come from the drag handles, the Ctrl+Shift+Arrow shortcuts or
  // the OS edge drag; whichever it was, remember it for the next launch.
  // Debounced because a drag fires "resize" on every frame.
  let saveSizeTimer: ReturnType<typeof setTimeout> | null = null;
  win.on("resize", () => {
    if (saveSizeTimer) clearTimeout(saveSizeTimer);
    saveSizeTimer = setTimeout(() => {
      saveSizeTimer = null;
      if (win.isDestroyed()) return;
      const [width, height] = win.getSize();
      setStoredWindowSize({ width, height });
    }, 400);
  });

  enforceStealthOnWindow(win);

  // mainWindow was never nulled on destroy — deferred timers (warmScreenSource's
  // 800ms reapply, the 2s startup kickoff) could still fire against a stale,
  // destroyed reference. applyStealthMode/removeStealthMode now guard on
  // isDestroyed() too, but this closes the gap at the source.
  win.on("closed", () => { if (mainWindow === win) mainWindow = null; });

  // Surface renderer failures to the terminal instead of leaving a silently blank
  // window — a transparent frameless window that fails to paint looks identical to
  // one that's simply "not visible", with no way to tell the difference otherwise.
  win.webContents.on("did-fail-load", (_e, errorCode, errorDescription, validatedURL) => {
    console.error(
      `[CloakIQ] ❌ Renderer failed to load (${errorCode} ${errorDescription}): ${validatedURL}`,
    );
  });
  win.webContents.on("render-process-gone", (_e, details) => {
    console.error("[CloakIQ] ❌ Renderer process gone:", JSON.stringify(details));
  });
  win.webContents.on("unresponsive", () => {
    console.error("[CloakIQ] ❌ Renderer became unresponsive");
  });
  win.webContents.on("preload-error", (_e, preloadPath, error) => {
    console.error(`[CloakIQ] ❌ Preload script error in ${preloadPath}:`, error);
  });
  if (!app.isPackaged) {
    win.webContents.on("console-message", (_e, level, message, line, sourceId) => {
      if (level >= 2) {
        // warning(2) / error(3) only — keep the terminal readable
        console.log(`[Renderer ${level === 3 ? "ERROR" : "WARN"}] ${message} (${sourceId}:${line})`);
      }
    });
  }

  if (process.env.ELECTRON_RENDERER_URL) {
    win.loadURL(process.env.ELECTRON_RENDERER_URL);
  } else {
    win.loadFile(path.join(__dirname, "../renderer/index.html"));
  }

  win.once("ready-to-show", () => {
    win.setOpacity(1);
    win.show();
    win.focus();
    win.setAlwaysOnTop(true, "screen-saver");
    keepOffTaskbar(win);
    if (app.isPackaged) applyStealthMode(win);
  });

  return win;
}

function toggleWindowVisibility() {
  if (!mainWindow) return;
  const isCurrentlyHidden = mainWindow.getOpacity() === 0 || !mainWindow.isVisible();
  if (isCurrentlyHidden) {
    mainWindow.setOpacity(1);
    // showInactive(), not show() + focus() — see hotkeys.ts's toggleVisibility
    // for why: this window never needs OS focus to work, and stealing it from
    // a fullscreen interview/assessment tab is what trips proctoring platforms'
    // "tab switched" detection.
    mainWindow.showInactive();
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.setAlwaysOnTop(true, "screen-saver");
    // The renderer decides whether the window takes the mouse: it does once
    // the pointer is over something the window draws.
    setMouseCapture(mainWindow, false);
    mainWindow.webContents.send("cloakiq:show");
    // The 0 -> 1 opacity jump can leave Windows' DWM holding a stale (blank)
    // composited frame for this window — same class of bug as the stealth-mode
    // repaint glitch, just triggered by the ordinary hide/show toggle instead of
    // SetWindowDisplayAffinity. Nudge it so it can never come back up blank.
    safeguardVisibility(mainWindow);
  } else {
    mainWindow.setOpacity(0);
    mainWindow.blur();
    // An invisible window must not swallow clicks meant for what is beneath it.
    setMouseCapture(mainWindow, false);
  }
}

function createTray(): Tray {
  const icon = nativeImage.createFromDataURL(TRAY_ICON_16);
  icon.addRepresentation({ scaleFactor: 2, dataURL: TRAY_ICON_32 });
  const t = new Tray(icon);
  // Same reasoning as index.html's <title> — not something capture-exclusion hides, and a
  // tooltip someone sees on hover shouldn't announce what the app is for.
  t.setToolTip("CloakIQ");
  t.setContextMenu(Menu.buildFromTemplate([
    { label: "Show/Hide CloakIQ", click: toggleWindowVisibility },
    {
      label: "Capture Screen",
      click: async () => {
        // Used to send the screenshot IPC event with no payload at all —
        // Home.tsx's listener assumed it always gets a real base64 image, so
        // the AI silently answered with no visual context and no error shown.
        try {
          const base64 = await captureFullScreen();
          mainWindow?.webContents.send("cloakiq:screenshot", base64);
        } catch (err) {
          const message = err instanceof Error ? err.message : "Screenshot capture failed";
          mainWindow?.webContents.send("cloakiq:capture-error", message);
        }
      },
    },
    { type: "separator" },
    { label: "Quit CloakIQ", click: () => app.quit() },
  ]));
  t.on("click", toggleWindowVisibility);
  return t;
}

// ── Single instance lock — MUST be before app.whenReady ──────────────────────
const gotTheLock = app.requestSingleInstanceLock();
if (!gotTheLock) {
  app.quit();
} else {
  // ── App ready ───────────────────────────────────────────────────────────────
  app.whenReady().then(() => {
    // Give the process the same identity for the Windows shell as the shortcut
    // the installer writes (electron-builder uses the appId), before any window
    // exists, so the shell treats the overlay as this app however it is started.
    if (process.platform === "win32") app.setAppUserModelId("io.github.ashish231309.cloakiq");

    protocol.registerFileProtocol("app", (request, callback) => {
      const url = request.url.replace("app://", "");
      const filePath = app.isPackaged
        ? path.join(process.resourcesPath, "app.asar", "out", "renderer", url)
        : path.join(__dirname, "../../out/renderer", url);
      callback({ path: filePath });
    });

    registerIpcHandlers();
    mainWindow = createMainWindow();
    // Tell the renderer where the pointer is, so its mouse-capture decision
    // can never go stale (the pointer leaving the window, the page changing
    // under a pointer that is not moving).
    const stopPointerWatch = watchPointer(mainWindow);
    app.on("before-quit", stopPointerWatch);
    tray = createTray();
    const hotkeyResult = registerHotkeys(mainWindow, getStoredShortcuts());
    if (!hotkeyResult.ok) {
      pendingHotkeyConflict = hotkeyResult.failed;
      mainWindow.webContents.send("cloakiq:hotkey-conflict", hotkeyResult.failed);
    }

    // Permissions
    mainWindow.webContents.session.setPermissionRequestHandler((_wc, permission, cb) => {
      cb(["media", "microphone", "camera", "audioCapture", "desktopCapture", "display-capture"].includes(permission));
    });
    mainWindow.webContents.session.setPermissionCheckHandler((_wc, permission) =>
      ["media", "microphone", "camera", "audioCapture", "desktopCapture", "display-capture"].includes(permission)
    );
    // useInterviewAudio's startInterview() calls getDisplayMedia() fresh every time the
    // user (re)enables audio — including mid-interview, after disabling and re-enabling
    // while already screen-sharing in Zoom/Meet/Teams. warmScreenSource() is kicked off
    // proactively (see setTimeout below) well before this normally fires, so this is
    // almost always just a cache read — no live remove-stealth/enumerate/reapply dance
    // in the middle of an active screen share, which is exactly the "window briefly
    // visible in Google Meet" bug users reported. The video track is stopped
    // immediately after this resolves anyway (only the loopback audio is used), so the
    // resolved screen source is safe to cache and reuse for the rest of the app session.
    mainWindow.webContents.session.setDisplayMediaRequestHandler((_req, cb) => {
      warmScreenSource().then(() => {
        if (cachedScreenSource) markAudioReady();
        // audio: "loopback" — captures ALL system audio including Zoom, Meet, Teams
        // This is the key flag that makes cross-app audio capture work on Windows
        cb(cachedScreenSource ? { video: cachedScreenSource, audio: "loopback" } : {});
      });
    });

    // Pre-warm the screen source now, while the user is very unlikely to already be
    // mid screen-share (app just launched) — by the time they actually join a call and
    // enable audio, the handler above should already have a cache hit. The delay lets
    // the window finish its initial show + first applyStealthMode() from
    // "ready-to-show" so the two stealth toggles don't race each other.
    setTimeout(() => warmScreenSource(), 2000);

    // The renderer asks before starting on its own: has the screen source
    // been warmed up (so nothing has to drop the capture exclusion mid-call)?
    ipcMain.handle("cloakiq:audio-ready", () => audioReady);
    startMeetingWatch();

    // IPC handlers
    ipcMain.handle("cloakiq:get-pending-hotkey-conflict", () => {
      const pending = pendingHotkeyConflict;
      pendingHotkeyConflict = null;
      return pending;
    });
    ipcMain.on("cloakiq:open-external", (_event, url: string) => {
      try {
        const parsed = new URL(url);
        if (["https:", "http:", "mailto:"].includes(parsed.protocol)) {
          shell.openExternal(url);
        }
      } catch { /* invalid URL — ignore */ }
    });
    // Drag handles in the renderer ask for a size; the limits live in
    // windowSize.ts so every way of resizing is clamped the same way.
    ipcMain.on("cloakiq:set-size", (_event, size: { width?: unknown; height?: unknown }) => {
      if (!mainWindow || !size || typeof size !== "object") return;
      const width = Number(size.width);
      const height = Number(size.height);
      if (!Number.isFinite(width) || !Number.isFinite(height)) return;
      setWindowSize(mainWindow, width, height);
    });
    // Whether the window takes the mouse is decided by the renderer — it is
    // the only side that knows what the window draws under the pointer — and
    // applied here. See mouseCapture.ts.
    ipcMain.on("cloakiq:mouse-state", (_event, capture: unknown) => {
      if (typeof capture === "boolean") setMouseCapture(mainWindow, capture);
    });
    ipcMain.on("cloakiq:set-opacity", (_event, value: number) => {
      if (mainWindow) mainWindow.setOpacity(Math.min(1, Math.max(0.1, value)));
    });
    ipcMain.on("cloakiq:hide", () => {
      if (mainWindow) { mainWindow.setOpacity(0); mainWindow.blur(); setMouseCapture(mainWindow, false); }
    });
    ipcMain.on("cloakiq:show", () => {
      if (mainWindow) {
        mainWindow.setOpacity(1);
        // showInactive(), not show() + focus() — see hotkeys.ts's toggleVisibility.
        mainWindow.showInactive();
        mainWindow.setAlwaysOnTop(true, "screen-saver");
        // Clicks fall through until the pointer is over something the window
        // draws; the renderer says so as soon as it is.
        setMouseCapture(mainWindow, false);
        mainWindow.webContents.send("cloakiq:show");
        safeguardVisibility(mainWindow);
        setTimeout(() => {
          if (mainWindow && !mainWindow.isDestroyed()) mainWindow.setAlwaysOnTop(true, "screen-saver");
        }, 150);
      }
    });
    ipcMain.on("cloakiq:quit", () => app.quit());
    ipcMain.on("cloakiq:get-version", (event) => { event.returnValue = app.getVersion(); });
    // Removed dead "cloakiq:move" handler — preload.ts never exposed a sender
    // for it (unreachable from the renderer), and window repositioning is
    // already fully covered by hotkeys.ts's registerMoveKeys()
    // (Ctrl+Up/Down/Left/Right global shortcuts).

  });

  app.on("window-all-closed", () => { if (process.platform !== "darwin") app.quit(); });
  app.on("before-quit", () => { unregisterHotkeys(); });
  app.on("activate", () => { if (BrowserWindow.getAllWindows().length === 0) mainWindow = createMainWindow(); });

}
