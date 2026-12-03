import { screen, type BrowserWindow } from "electron";

// The overlay has no title bar, so there is nothing to drag its edges from and
// no visible hint that it can be resized at all. Everything that changes the
// size — the drag handles in the renderer, the Ctrl+Shift+Arrow shortcuts, and
// the OS-level edge drag that a frameless window still allows — goes through
// setWindowSize() so one set of limits applies everywhere.

export const DEFAULT_WINDOW_SIZE = { width: 700, height: 600 };
export const MIN_WINDOW_SIZE = { width: 400, height: 300 };
/** Pixels added or removed per Ctrl+Shift+Arrow press. */
export const RESIZE_STEP = 50;
/** Gap kept between the window and the edge of the display's work area. */
const SCREEN_MARGIN = 40;

/** The size `win` may take: between the minimum and (almost) the whole work area. */
export function limitsFor(win: BrowserWindow): { minWidth: number; minHeight: number; maxWidth: number; maxHeight: number } {
  const area = screen.getDisplayMatching(win.getBounds()).workArea;
  return {
    minWidth: MIN_WINDOW_SIZE.width,
    minHeight: MIN_WINDOW_SIZE.height,
    maxWidth: Math.max(MIN_WINDOW_SIZE.width, area.width - SCREEN_MARGIN),
    maxHeight: Math.max(MIN_WINDOW_SIZE.height, area.height - SCREEN_MARGIN),
  };
}

/** Applies `width` x `height` within the limits and returns what was actually set. */
export function setWindowSize(win: BrowserWindow, width: number, height: number): { width: number; height: number } {
  const { minWidth, minHeight, maxWidth, maxHeight } = limitsFor(win);
  const w = Math.round(Math.min(Math.max(Number.isFinite(width) ? width : minWidth, minWidth), maxWidth));
  const h = Math.round(Math.min(Math.max(Number.isFinite(height) ? height : minHeight, minHeight), maxHeight));
  win.setSize(w, h);

  // Growing keeps the top-left corner where it was, which can push the window
  // past the right/bottom edge of the screen. Slide it back into view.
  const area = screen.getDisplayMatching(win.getBounds()).workArea;
  const [x, y] = win.getPosition();
  const nx = Math.min(Math.max(x, area.x), Math.max(area.x, area.x + area.width - w));
  const ny = Math.min(Math.max(y, area.y), Math.max(area.y, area.y + area.height - h));
  if (nx !== x || ny !== y) win.setPosition(nx, ny);

  return { width: w, height: h };
}

/** Grows or shrinks the window by a number of pixels. */
export function resizeWindowBy(win: BrowserWindow, dx: number, dy: number): { width: number; height: number } {
  const [w, h] = win.getSize();
  return setWindowSize(win, w + dx, h + dy);
}
