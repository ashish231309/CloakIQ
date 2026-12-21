import { useCallback, useEffect, useRef } from "react";

/**
 * Decides, continuously, whether the window takes the mouse.
 *
 * The window is bigger than what it draws: the cards float on a transparent
 * background, so clicks have to fall through wherever nothing is drawn. That
 * used to be decided by enter/leave handlers on individual cards, which only
 * fire when the pointer crosses a card's edge. Anything that changed the state
 * while the pointer stayed where it was — a hotkey that makes the window
 * click-through, a panel closing, a screen appearing under the pointer — left
 * the window click-through with the pointer sitting on top of a button that
 * could not be clicked.
 *
 * Here the answer is recomputed from where the pointer is and what is under it
 * right now: on every mouse move, whenever the page changes, and on every
 * report from the main process (which is the side that knows when the pointer
 * has left the window). The main process applies the answer, and refuses it
 * while the window is hidden.
 */

interface PointerReport {
  /** The pointer is inside the window. */
  inside: boolean;
  /** Where it is, in the window's own coordinates. */
  x: number;
  y: number;
  /** What the main process is doing with the mouse right now. */
  captured: boolean;
}

/** How long a real mouse move is trusted over the main process' report. */
const FRESH_MOVE_MS = 800;
/** How long a pointer press is assumed to be a drag still in progress. */
const HELD_MS = 8000;
/** How far around the pointer is tested as well, so the window is already
 *  taking the mouse a moment before the pointer reaches a card. */
const HALO: ReadonlyArray<readonly [number, number]> = [
  [6, 0], [-6, 0], [0, 6], [0, -6],
];

/** The page shell: what is under the pointer where the window draws nothing. */
function isBackground(el: Element): boolean {
  return el === document.body || el === document.documentElement || el === document.getElementById("root");
}

/** True when something the window draws is at this point of the page. */
function overSurface(x: number, y: number): boolean {
  // No hit testing available: take the mouse rather than risk losing it.
  if (typeof document.elementFromPoint !== "function") return true;
  const drawn = (px: number, py: number): boolean => {
    const el = document.elementFromPoint(px, py);
    return !!el && !isBackground(el);
  };
  return drawn(x, y) || HALO.some(([dx, dy]) => drawn(x + dx, y + dy));
}

export function useMouseCapture(): { sync: () => void } {
  const syncRef = useRef<() => void>(() => {});

  useEffect(() => {
    let lastMove: { x: number; y: number; at: number } | null = null;
    let heldSince: number | null = null;
    let sent: boolean | null = null;
    let queued = false;

    const held = (): boolean => heldSince !== null && Date.now() - heldSince < HELD_MS;

    const send = (capture: boolean): void => {
      sent = capture;
      window.cloakiq.setMouseCapture(capture);
    };

    /** The answer for one point of the page. A drag in progress always keeps the mouse. */
    const decide = (x: number, y: number): boolean => held() || overSurface(x, y);

    const recheck = (): void => {
      if (queued) return;
      queued = true;
      // A timer, not requestAnimationFrame: the window is regularly made
      // invisible while it stays mapped, and a frame that never comes would
      // leave this queued for good.
      setTimeout(() => {
        queued = false;
        // Only a recent position says anything about where the pointer is
        // now; otherwise the next report from the main process decides.
        if (!lastMove || Date.now() - lastMove.at > FRESH_MOVE_MS) return;
        const want = decide(lastMove.x, lastMove.y);
        if (want !== sent) send(want);
      }, 16);
    };

    const onMove = (e: MouseEvent): void => {
      lastMove = { x: e.clientX, y: e.clientY, at: Date.now() };
      const want = decide(e.clientX, e.clientY);
      if (want !== sent) send(want);
    };
    const onDown = (): void => {
      heldSince = Date.now();
      if (sent !== true) send(true);
    };
    const onUp = (): void => {
      heldSince = null;
      recheck();
    };
    const onBlur = (): void => {
      heldSince = null;
    };

    const offPointer = window.cloakiq.onPointer((p: PointerReport) => {
      let want: boolean;
      if (held()) want = true;
      else if (!p.inside) want = false;
      else if (lastMove && Date.now() - lastMove.at < FRESH_MOVE_MS) want = overSurface(lastMove.x, lastMove.y);
      else want = overSurface(p.x, p.y);
      // The main process says what it is doing, so a state it changed on its
      // own (a hotkey, a show) is corrected here as well.
      if (want !== p.captured) send(want);
    });

    window.addEventListener("mousemove", onMove, { passive: true });
    window.addEventListener("pointerdown", onDown, true);
    window.addEventListener("pointerup", onUp, true);
    window.addEventListener("pointercancel", onUp, true);
    window.addEventListener("blur", onBlur);
    window.addEventListener("resize", recheck);
    const observer = new MutationObserver(recheck);
    observer.observe(document.body, { childList: true, subtree: true });

    // The main process shows the window, or otherwise changes the mouse state
    // on its own (a hotkey), and asks for the answer to be worked out again.
    // Whatever drag was in progress is over by then.
    syncRef.current = () => {
      heldSince = null;
      sent = null;
      recheck();
    };

    return () => {
      syncRef.current = () => {};
      offPointer();
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("pointerup", onUp, true);
      window.removeEventListener("pointercancel", onUp, true);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("resize", recheck);
      observer.disconnect();
    };
  }, []);

  const sync = useCallback(() => syncRef.current(), []);
  return { sync };
}
