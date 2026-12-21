import type { BrowserWindow } from "electron";

/**
 * Keeps the overlay off the taskbar (and out of Alt+Tab).
 *
 * On Windows, Electron's `skipTaskbar` only asks the shell to delete the
 * window's taskbar button at the moment it is called. A window that is created
 * hidden has no button to delete yet, and the shell makes a new one the first
 * time the window is shown — so the option alone is not enough. The request
 * has to be repeated after the window has been shown, and again after anything
 * that can bring the button back (a restore, the taskbar restarting).
 *
 * The window is also created as a tool window, which the shell never puts on
 * the taskbar in the first place. This is the second line of defence, and it
 * costs nothing to keep both.
 */
export function hideFromTaskbar(win: BrowserWindow | null): void {
  if (!win || win.isDestroyed()) return;
  try {
    win.setSkipTaskbar(true);
  } catch {
    // Best-effort: the shell can refuse while it is restarting.
  }
}
