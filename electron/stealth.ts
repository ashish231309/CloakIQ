/**
 * Native Win32 stealth utilities for CloakIQ.
 *
 * Uses SetWindowDisplayAffinity (user32.dll) to apply the strongest
 * capture-exclusion flag available on the current Windows version.
 *
 * Flag hierarchy:
 *   WDA_EXCLUDEFROMCAPTURE (0x11) — Win10 2004+ — completely invisible in any capture
 *   WDA_MONITOR            (0x01) — Win10 older  — hidden from most capture APIs
 *   WDA_NONE               (0x00) — normal window
 *
 * Uses `koffi` for FFI (no gyp compilation needed, works on all Node versions).
 *
 * The read-back: GetWindowDisplayAffinity reports what Windows actually
 * has on the window, so the app can tell the user whether its private mode is
 * really on instead of assuming the call worked. The read-back never turns
 * stealth off and never loops: at most one re-apply per window handle.
 */
import { app, BrowserWindow } from "electron";

// Win32 affinity constants
const WDA_NONE = 0x00000000;
const WDA_MONITOR = 0x00000001;
const WDA_EXCLUDEFROMCAPTURE = 0x00000011;

// Cache the koffi function so we don't reload the DLL every call
let cachedSetWindowDisplayAffinity:
  | ((hwnd: number, affinity: number) => number)
  | null = null;
let cachedGetWindowDisplayAffinity:
  | ((hwnd: number) => { ok: boolean; affinity: number })
  | null = null;
let koffiAvailable: boolean | null = null;

// ── Test-only hook ───────────────────────────────────────────────────────────
// Lets the unit test (tests/stealth/stealth.test.ts) supply a fake native
// function and reset the per-handle bookkeeping, so the once-per-HWND logic can
// be exercised without loading user32.dll. The app never calls this.
let testNativeOverride: ((hwnd: number, affinity: number) => number) | null = null;
// The fake read-back. Returns the affinity Windows would report, or null
// when the call would fail.
let testGetOverride: ((hwnd: number) => number | null) | null = null;

export function __setNativeApiForTests(
  fn: ((hwnd: number, affinity: number) => number) | null,
  getFn: ((hwnd: number) => number | null) | null = null,
): void {
  testNativeOverride = fn;
  testGetOverride = getFn;
  cachedSetWindowDisplayAffinity = null;
  cachedGetWindowDisplayAffinity = null;
  koffiAvailable = null;
  appliedHWnds.clear();
  lastNudgeAt.clear();
  reappliedHWnds.clear();
  removedAt.clear();
  protectedWindows = new WeakSet<object>();
  lastStatus = null;
}

function getSetWindowDisplayAffinity():
  | ((hwnd: number, affinity: number) => number)
  | null {
  if (testNativeOverride) return testNativeOverride;
  if (koffiAvailable === false) return null;
  if (cachedSetWindowDisplayAffinity) return cachedSetWindowDisplayAffinity;

  try {
    const koffi = require("koffi");
    const user32 = koffi.load("user32.dll");

    // HWND is a pointer-sized integer — use intptr for the handle value
    cachedSetWindowDisplayAffinity = user32.func(
      "int __stdcall SetWindowDisplayAffinity(intptr hwnd, uint32 dwAffinity)",
    );
    koffiAvailable = true;
    return cachedSetWindowDisplayAffinity;
  } catch (err) {
    console.warn("[CloakIQ Stealth] koffi not available:", err);
    koffiAvailable = false;
    return null;
  }
}

function getGetWindowDisplayAffinity():
  | ((hwnd: number) => { ok: boolean; affinity: number })
  | null {
  if (testGetOverride) {
    const fake = testGetOverride;
    return (hwnd) => {
      const affinity = fake(hwnd);
      return affinity === null ? { ok: false, affinity: 0 } : { ok: true, affinity };
    };
  }
  if (koffiAvailable === false) return null;
  if (cachedGetWindowDisplayAffinity) return cachedGetWindowDisplayAffinity;

  try {
    const koffi = require("koffi");
    const user32 = koffi.load("user32.dll");
    // The second parameter is an out-parameter: koffi gives us a pointer to one
    // uint32 that Windows fills in, and we read it back after the call.
    const fn = user32.func(
      "bool __stdcall GetWindowDisplayAffinity(intptr hwnd, uint32 *pdwAffinity)",
    );
    const out = koffi.alloc("uint32", 1);
    cachedGetWindowDisplayAffinity = (hwnd: number) => {
      const ok = !!fn(hwnd, out);
      return { ok, affinity: ok ? Number(koffi.decode(out, "uint32")) : 0 };
    };
    return cachedGetWindowDisplayAffinity;
  } catch (err) {
    console.warn("[CloakIQ Stealth] GetWindowDisplayAffinity not available:", err);
    return null;
  }
}

/**
 * Extract the HWND integer value from Electron's getNativeWindowHandle() Buffer.
 * On x64 Windows, HWND is 8 bytes; on x86 it's 4 bytes.
 */
function readHWND(hwndBuffer: Buffer): number {
  if (process.arch === "x64" || process.arch === "arm64") {
    // 8-byte handle — read as BigInt, convert to Number
    // Window handles are small values, safe to convert
    return Number(hwndBuffer.readBigUInt64LE(0));
  }
  return hwndBuffer.readUInt32LE(0);
}

// HWNDs for which SetWindowDisplayAffinity has already succeeded.
// The affinity flag persists for the entire life of the HWND — Windows does NOT
// reset it on show/hide/focus/blur/minimize/restore. Re-issuing the native call on
// every one of those events (as this used to do, guarded only by a 3s time debounce)
// still made repeated calls during normal navigation and glitched the DWM compositor
// badly enough that the window would drop out of its own screen's rendering too.
// Calling it once per HWND for real removes the repeat calls entirely instead of just
// throttling them.
const appliedHWnds = new Set<number>();

// Handles for which the read-back has already disagreed once and the flag
// was applied a second time. A handle is never re-applied a third time: the
// repeated native calls are what glitched the compositor before.
const reappliedHWnds = new Set<number>();
// When the exclusion was deliberately lifted (the one-time screen-source
// warm-up), so a read-back inside that window isn't treated as a failure.
const removedAt = new Map<number, number>();
const REMOVED_GRACE_MS = 5000;
// What this module last asked Electron for, per window.
let protectedWindows = new WeakSet<object>();
// The most recent read-back, for the renderer.
let lastStatus: StealthStatus | null = null;

/**
 * Force Windows' DWM to recomposite this window right after its display-affinity flag
 * changes. SetWindowDisplayAffinity can leave the compositor holding a stale frame for
 * the HWND it was just applied to, which is what makes the window vanish from the
 * user's own screen. An imperceptible opacity nudge (1 -> 0.999 -> 1) forces a fresh
 * composite pass without any visible flicker, and reliably brings the window back.
 */
function nudgeRepaint(win: BrowserWindow): void {
  try {
    if (win.isDestroyed()) return;
    const opacity = win.getOpacity();
    win.setOpacity(Math.max(0, opacity - 0.001));
    setTimeout(() => {
      try {
        if (!win.isDestroyed()) win.setOpacity(opacity);
      } catch {
        // Best-effort
      }
    }, 30);
  } catch {
    // Best-effort
  }
}

/**
 * Apply the strongest available capture exclusion to a BrowserWindow.
 * Only ever issues the native SetWindowDisplayAffinity call once per HWND — safe to
 * call from show/focus/restore handlers as a no-op safety net without risking the
 * compositor glitch that repeated calls caused. Every successful call is followed by a
 * repaint nudge so the window can never get stuck invisible on the real screen.
 */
export function applyStealthMode(win: BrowserWindow, force = false): void {
  // Dev-only escape hatch so a design/screenshot session can actually see the
  // real rendered window — WDA_EXCLUDEFROMCAPTURE blocks every screen-capture
  // API, including the one used to visually verify UI changes. Requires
  // BOTH an explicit env var AND a non-packaged build, so this can never
  // affect a real installed app regardless of the env var's value.
  if (!app.isPackaged && process.env.CLOAKIQ_DISABLE_STEALTH === "1") return;
  // Called from deferred timers (warmScreenSource's 800ms reapply, the 2s
  // startup kickoff) against the module-level mainWindow, which main.ts never
  // nulls on destroy — if the window closes while one of those is pending,
  // this would otherwise throw synchronously on a destroyed BrowserWindow
  // with no top-level error handler to catch it, crashing the whole process.
  if (win.isDestroyed()) return;
  // Always set Electron's built-in protection as baseline (uses WDA_MONITOR internally)
  win.setContentProtection(true);
  protectedWindows.add(win as unknown as object);

  if (process.platform !== "win32") {
    // macOS: setContentProtection(true) already calls NSWindowSharingType.none
    return;
  }

  const SetWindowDisplayAffinity = getSetWindowDisplayAffinity();
  if (!SetWindowDisplayAffinity) return;

  try {
    const hwndBuffer = win.getNativeWindowHandle();
    const hwnd = readHWND(hwndBuffer);

    // Already applied successfully for this window handle — nothing to do.
    // (`force` is only ever passed by the read-back, once per handle.)
    if (!force && appliedHWnds.has(hwnd)) return;
    appliedHWnds.delete(hwnd);

    // Try strongest flag first — WDA_EXCLUDEFROMCAPTURE (Win10 2004+)
    let success = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    if (success) {
      appliedHWnds.add(hwnd);
      console.log(
        "[CloakIQ Stealth] ✅ WDA_EXCLUDEFROMCAPTURE applied — fully invisible to capture",
      );
      setTimeout(() => nudgeRepaint(win), 50);
      return;
    }

    // Fall back to WDA_MONITOR for older Windows builds
    success = SetWindowDisplayAffinity(hwnd, WDA_MONITOR);
    if (success) {
      appliedHWnds.add(hwnd);
      console.log(
        "[CloakIQ Stealth] ⚠️ WDA_MONITOR applied — standard stealth",
      );
      setTimeout(() => nudgeRepaint(win), 50);
      return;
    }

    console.warn(
      "[CloakIQ Stealth] ❌ SetWindowDisplayAffinity failed, relying on Electron fallback",
    );
  } catch (err) {
    console.warn("[CloakIQ Stealth] FFI call error:", err);
  }
}

const lastNudgeAt = new Map<number, number>();

/**
 * Cheap, throttled safety net — call freely from show/focus/restore handlers. Unlike
 * applyStealthMode (which touches the native API at most once per HWND), this only
 * ever calls Electron's own setOpacity, so it's safe to run on every such event; it's
 * throttled purely to avoid pointless work, not to dodge a compositor risk.
 */
export function safeguardVisibility(win: BrowserWindow): void {
  if (process.platform !== "win32") return;
  try {
    if (win.isDestroyed()) return;
    const hwndBuffer = win.getNativeWindowHandle();
    const hwnd = readHWND(hwndBuffer);
    const now = Date.now();
    if (now - (lastNudgeAt.get(hwnd) || 0) < 2000) return;
    lastNudgeAt.set(hwnd, now);
    nudgeRepaint(win);
  } catch {
    // Best-effort
  }
}

/**
 * Remove capture exclusion (restore normal window behavior).
 */
export function removeStealthMode(win: BrowserWindow): void {
  if (win.isDestroyed()) return;
  win.setContentProtection(false);
  protectedWindows.delete(win as unknown as object);

  if (process.platform !== "win32") return;

  const SetWindowDisplayAffinity = getSetWindowDisplayAffinity();
  if (!SetWindowDisplayAffinity) return;

  try {
    const hwnd = readHWND(win.getNativeWindowHandle());
    SetWindowDisplayAffinity(hwnd, WDA_NONE);
    appliedHWnds.delete(hwnd);
    removedAt.set(hwnd, Date.now());
  } catch {
    // Best-effort
  }
}

// ── Reading the flag back ───────────────────────────────────────────────────

export interface StealthStatus {
  /** Windows can report its display-affinity flag. */
  supported: boolean;
  /** Electron's own content protection, as this module last set it. */
  contentProtection: boolean;
  /** What Windows reports for the window: 0x11, 0x01, 0x00, or null when unreadable. */
  affinity: number | null;
  /** The window is excluded from capture right now. */
  verified: boolean;
  state: "verified" | "unverified" | "unreadable" | "unsupported";
  detail: string;
  checkedAt: number;
}

function contentProtectionOn(win: BrowserWindow): boolean {
  const getter = (win as unknown as { isContentProtected?: () => boolean }).isContentProtected;
  if (typeof getter === "function") {
    try {
      return !!getter.call(win);
    } catch {
      // fall through to what this module last set
    }
  }
  return protectedWindows.has(win as unknown as object);
}

const hex = (n: number): string => `0x${n.toString(16).padStart(2, "0")}`;

/**
 * Reads Windows' display-affinity flag back for a window and reports whether
 * the window is really excluded from capture. Read-only, except that a
 * disagreement gets the flag applied once more — at most once per window
 * handle, never in a loop.
 */
export function verifyStealthMode(win: BrowserWindow): StealthStatus {
  const checkedAt = Date.now();
  const base = { supported: false, contentProtection: false, affinity: null, verified: false, checkedAt };
  if (win.isDestroyed()) {
    lastStatus = { ...base, state: "unsupported", detail: "The window no longer exists." };
    return lastStatus;
  }
  if (!app.isPackaged && process.env.CLOAKIQ_DISABLE_STEALTH === "1") {
    lastStatus = { ...base, state: "unverified", detail: "Stealth is switched off in this development build." };
    return lastStatus;
  }
  if (process.platform !== "win32") {
    lastStatus = {
      ...base,
      state: "unsupported",
      contentProtection: contentProtectionOn(win),
      detail: "Reading the flag back is a Windows feature; Electron's own content protection is applied.",
    };
    return lastStatus;
  }

  const protectedNow = contentProtectionOn(win);
  const GetWindowDisplayAffinity = getGetWindowDisplayAffinity();
  if (!GetWindowDisplayAffinity) {
    lastStatus = {
      ...base,
      supported: false,
      contentProtection: protectedNow,
      state: "unreadable",
      detail: "This machine does not let the app read the flag back.",
    };
    return lastStatus;
  }

  const hwnd = readHWND(win.getNativeWindowHandle());
  const read = () => {
    const { ok, affinity } = GetWindowDisplayAffinity(hwnd);
    const excluded = ok && (affinity === WDA_EXCLUDEFROMCAPTURE || affinity === WDA_MONITOR);
    return { ok, affinity, excluded };
  };
  const report = (r: ReturnType<typeof read>, detail: string): StealthStatus => {
    lastStatus = {
      supported: true,
      contentProtection: protectedNow,
      affinity: r.ok ? r.affinity : null,
      verified: r.excluded && protectedNow,
      state: r.excluded && protectedNow ? "verified" : r.ok ? "unverified" : "unreadable",
      detail,
      checkedAt: Date.now(),
    };
    return lastStatus;
  };

  let r = read();
  if (r.excluded && protectedNow) {
    return report(r, `Windows reports ${hex(r.affinity)} on this window — it is excluded from capture.`);
  }
  // The call itself failed: there is nothing to disagree with, so nothing is
  // re-applied on a guess.
  if (!r.ok) {
    return report(r, "Windows did not report a flag for this window.");
  }

  // The exclusion was lifted on purpose a moment ago (screen-source warm-up).
  if (Date.now() - (removedAt.get(hwnd) ?? 0) < REMOVED_GRACE_MS) {
    return report(r, "The flag is being restored after the one-time screen-source warm-up.");
  }

  if (reappliedHWnds.has(hwnd)) {
    console.warn(
      `[CloakIQ Stealth] ❌ read-back still reports ${r.ok ? hex(r.affinity) : "no flag"} — not applying it again`,
    );
    return report(r, `Windows reports ${r.ok ? hex(r.affinity) : "no flag"} on this window, and applying it again did not help.`);
  }

  // One re-apply per handle, then read back once more.
  reappliedHWnds.add(hwnd);
  console.warn(
    `[CloakIQ Stealth] ⚠️ read-back reports ${r.ok ? hex(r.affinity) : "no flag"} — applying the flag once more`,
  );
  applyStealthMode(win, true);
  r = read();
  if (r.excluded && protectedNow) {
    return report(r, `Windows reports ${hex(r.affinity)} after re-applying — the window is excluded from capture.`);
  }
  console.warn(
    `[CloakIQ Stealth] ❌ read-back still reports ${r.ok ? hex(r.affinity) : "no flag"} after re-applying`,
  );
  return report(r, `Windows reports ${r.ok ? hex(r.affinity) : "no flag"} on this window even after re-applying it.`);
}

/** The most recent read-back, or null when nothing has been checked yet. */
export function getStealthStatus(): StealthStatus | null {
  return lastStatus;
}
