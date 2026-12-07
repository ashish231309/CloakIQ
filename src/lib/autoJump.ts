// When a new automatic answer may take over the view.
//
// The rule (kept pure so it can be tested without a browser):
//   • the setting is on,
//   • the user is on the newest page (the answer arrives behind them, not
//     behind a page they deliberately went back to),
//   • they have not scrolled, typed or clicked for two seconds.

export const AUTO_JUMP_IDLE_MS = 2000;

export interface AutoJumpInput {
  enabled: boolean;
  /** The page on screen is the newest one, or the one right before the new answer. */
  onNewest: boolean;
  /** Milliseconds since the user last scrolled or interacted. */
  idleMs: number;
  minIdleMs?: number;
}

export function canAutoJump(input: AutoJumpInput): boolean {
  const minIdle = input.minIdleMs ?? AUTO_JUMP_IDLE_MS;
  return input.enabled && input.onNewest && input.idleMs >= minIdle;
}
