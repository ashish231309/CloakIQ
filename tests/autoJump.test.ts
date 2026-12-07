// When a new automatic answer may take over the view.
import test from "node:test";
import assert from "node:assert/strict";
import { AUTO_JUMP_IDLE_MS, canAutoJump } from "../src/lib/autoJump";

test("jumps when the setting is on, the user is on the newest page and idle for two seconds", () => {
  assert.equal(canAutoJump({ enabled: true, onNewest: true, idleMs: AUTO_JUMP_IDLE_MS }), true);
  assert.equal(canAutoJump({ enabled: true, onNewest: true, idleMs: 60_000 }), true);
});

test("never jumps with the setting off", () => {
  assert.equal(canAutoJump({ enabled: false, onNewest: true, idleMs: 60_000 }), false);
});

test("never jumps away from an older page the user went back to", () => {
  assert.equal(canAutoJump({ enabled: true, onNewest: false, idleMs: 60_000 }), false);
});

test("never jumps while the user is reading (scrolled, typed or clicked in the last two seconds)", () => {
  assert.equal(canAutoJump({ enabled: true, onNewest: true, idleMs: 0 }), false);
  assert.equal(canAutoJump({ enabled: true, onNewest: true, idleMs: AUTO_JUMP_IDLE_MS - 1 }), false);
});

test("the idle threshold can be overridden", () => {
  assert.equal(canAutoJump({ enabled: true, onNewest: true, idleMs: 500, minIdleMs: 400 }), true);
  assert.equal(canAutoJump({ enabled: true, onNewest: true, idleMs: 300, minIdleMs: 400 }), false);
});
