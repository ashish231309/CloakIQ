import { screen, type BrowserWindow } from "electron";

/**
 * Who takes the mouse.
 *
 * The overlay window is larger than what it draws: its cards float on a
 * transparent background, and the window has to let clicks fall through
 * wherever nothing is drawn. Which part of the window is "something" is a
 * question only the renderer can answer — it owns the page — so the renderer
 * decides and this module applies the answer.
 *
 * The renderer is told where the pointer is (see watchPointer) and also sees
 * every mouse move Electron forwards while the window is click-through. The
 * answer therefore always reflects the pointer as it is now, and never a state
 * left over from an earlier screen, panel or hotkey.
 */

/** What the window is doing with the mouse right now. */
let captured = true;

/** True while the window takes the mouse; false while clicks fall through it. */
export function isMouseCaptured(): boolean {
  return captured;
}

/**
 * Makes `win` take the mouse, or lets clicks fall through it.
 *
 * A hidden window (opacity 0) never takes the mouse, whatever is asked: it
 * would swallow clicks meant for whatever is underneath without being seen.
 */
export function setMouseCapture(win: BrowserWindow | null, capture: boolean): void {
  if (!win || win.isDestroyed()) return;
  const hidden = win.getOpacity() === 0;
  if (capture && hidden) return;
  captured = capture;
  // Mouse moves are only forwarded while the window is click-through and
  // visible: a hidden window has nothing to react to them.
  win.setIgnoreMouseEvents(!capture, { forward: !capture && !hidden });
}

/**
 * Where the pointer is, relative to the top-left corner of the page.
 *
 * Measured against the page's own area (getContentBounds), not the window's:
 * on Windows a frameless, resizable window is a few pixels larger than its
 * page on the left, right and bottom (the invisible resize border), and the
 * page's coordinates do not include that.
 */
export function pointerPosition(win: BrowserWindow): { inside: boolean; x: number; y: number } {
  const page = win.getContentBounds();
  const cursor = screen.getCursorScreenPoint();
  const x = cursor.x - page.x;
  const y = cursor.y - page.y;
  const inside = x >= 0 && y >= 0 && x < page.width && y < page.height;
  return { inside, x, y };
}

/** How often an unchanged pointer is still reported, as a safety net. */
const HEARTBEAT_MS = 300;

/**
 * Tells the renderer where the pointer is, for as long as the window is
 * visible: whenever the pointer (or the window) has moved since the last
 * report, and at least every HEARTBEAT_MS. Returns a function that stops it.
 *
 * The renderer uses this to notice that the pointer has left the window, to
 * re-check after the page changed under a pointer that is not moving, and as a
 * second opinion when no mouse move has been forwarded at all.
 */
export function watchPointer(win: BrowserWindow, intervalMs = 150): () => void {
  let last = "";
  let lastSentAt = 0;
  const report = (): void => {
    if (win.isDestroyed() || !win.isVisible() || win.getOpacity() === 0) return;
    const pointer = { ...pointerPosition(win), captured };
    const now = Date.now();
    const key = `${pointer.inside}:${pointer.x}:${pointer.y}:${pointer.captured}`;
    if (key === last && now - lastSentAt < HEARTBEAT_MS) return;
    last = key;
    lastSentAt = now;
    try {
      win.webContents.send("cloakiq:pointer", pointer);
    } catch {
      // Best-effort: a window that is going away can refuse the send.
    }
  };
  const timer = setInterval(report, intervalMs);
  return () => clearInterval(timer);
}
