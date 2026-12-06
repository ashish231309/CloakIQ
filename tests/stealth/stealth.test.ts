// Stealth-mode regression test.
//
// The real electron/stealth.ts is bundled with a stubbed "electron" module and
// a fake native SetWindowDisplayAffinity, so the once-per-HWND bookkeeping, the
// affinity constants and the dev-only opt-out are exercised without user32.dll.
// It also re-asserts the four build markers on the compiled main process.
//
// The Windows-only branches are reached on any platform by overriding
// process.platform around each case.
import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { app } from "electron";

import {
  applyStealthMode,
  removeStealthMode,
  safeguardVisibility,
  __setNativeApiForTests,
} from "../../electron/stealth";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const WDA_EXCLUDEFROMCAPTURE = 0x11;
const WDA_MONITOR = 0x01;
const WDA_NONE = 0x00;

const realPlatform = process.platform;
Object.defineProperty(process, "platform", { value: "win32", configurable: true });
test.after(() => {
  Object.defineProperty(process, "platform", { value: realPlatform, configurable: true });
});

function handle(n: number): Buffer {
  const b = Buffer.alloc(8);
  b.writeBigUInt64LE(BigInt(n));
  return b;
}

interface FakeWindow {
  isDestroyed: () => boolean;
  setContentProtection: (on: boolean) => void;
  getNativeWindowHandle: () => Buffer;
  getOpacity: () => number;
  setOpacity: (o: number) => void;
  protection: boolean[];
}

function fakeWindow(hwnd: number, destroyed = false): FakeWindow {
  const win: FakeWindow = {
    destroyed,
    protection: [],
    isDestroyed: () => win.destroyed,
    setContentProtection: (on) => win.protection.push(on),
    getNativeWindowHandle: () => handle(hwnd),
    getOpacity: () => 1,
    setOpacity: () => {},
  } as FakeWindow;
  return win;
}

function withNative<T>(fn: ((hwnd: number, affinity: number) => number) | null, body: () => T): T {
  __setNativeApiForTests(fn);
  try {
    return body();
  } finally {
    __setNativeApiForTests(null);
  }
}

test("applyStealthMode asks Windows to exclude the window from capture", () => {
  const calls: { hwnd: number; affinity: number }[] = [];
  const win = fakeWindow(4242);
  withNative(
    (hwnd, affinity) => {
      calls.push({ hwnd, affinity });
      return 1;
    },
    () => applyStealthMode(win as never),
  );
  assert.deepEqual(calls, [{ hwnd: 4242, affinity: WDA_EXCLUDEFROMCAPTURE }]);
  assert.deepEqual(win.protection, [true]);
});

test("re-applying to the same window handle does not call the native API again", () => {
  const calls: number[] = [];
  const win = fakeWindow(777);
  withNative(
    (hwnd) => {
      calls.push(hwnd);
      return 1;
    },
    () => {
      applyStealthMode(win as never);
      applyStealthMode(win as never);
      applyStealthMode(win as never);
    },
  );
  assert.deepEqual(calls, [777]);
  assert.deepEqual(win.protection, [true, true, true], "Electron's own baseline is always refreshed");
});

test("an older Windows build falls back to WDA_MONITOR", () => {
  const affinities: number[] = [];
  const win = fakeWindow(99);
  withNative(
    (_hwnd, affinity) => {
      affinities.push(affinity);
      return affinity === WDA_EXCLUDEFROMCAPTURE ? 0 : 1; // 0 = ERROR_INVALID_PARAMETER
    },
    () => applyStealthMode(win as never),
  );
  assert.deepEqual(affinities, [WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR]);
});

test("a failed native call is not cached, so the next show/focus retries", () => {
  let attempts = 0;
  const win = fakeWindow(31337);
  withNative(
    () => {
      attempts += 1;
      return 0;
    },
    () => {
      applyStealthMode(win as never);
      applyStealthMode(win as never);
    },
  );
  assert.equal(attempts, 4); // two tries (EXCLUDEFROMCAPTURE + MONITOR) per call
});

test("removeStealthMode clears the bookkeeping and passes WDA_NONE", () => {
  const calls: number[] = [];
  const win = fakeWindow(5);
  withNative(
    (_hwnd, affinity) => {
      calls.push(affinity);
      return 1;
    },
    () => {
      applyStealthMode(win as never);
      removeStealthMode(win as never);
      applyStealthMode(win as never);
    },
  );
  assert.deepEqual(calls, [WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WDA_EXCLUDEFROMCAPTURE]);
  assert.deepEqual(win.protection, [true, false, true]);
});

test("a destroyed window is never touched (no crash from a deferred timer)", () => {
  let called = false;
  const win = fakeWindow(1, true);
  withNative(
    () => {
      called = true;
      return 1;
    },
    () => {
      applyStealthMode(win as never);
      removeStealthMode(win as never);
      safeguardVisibility(win as never);
    },
  );
  assert.equal(called, false);
  assert.deepEqual(win.protection, []);
});

test("CLOAKIQ_DISABLE_STEALTH=1 only works in a non-packaged build", () => {
  const previous = process.env.CLOAKIQ_DISABLE_STEALTH;
  const calls: number[] = [];
  const packaged = app as { isPackaged: boolean };
  const wasPackaged = packaged.isPackaged;
  withNative(
    (_hwnd, affinity) => {
      calls.push(affinity);
      return 1;
    },
    () => {
      process.env.CLOAKIQ_DISABLE_STEALTH = "1";
      packaged.isPackaged = false;
      applyStealthMode(fakeWindow(1) as never);
      assert.deepEqual(calls, []);

      packaged.isPackaged = true;
      applyStealthMode(fakeWindow(1) as never);
      assert.deepEqual(calls, [WDA_EXCLUDEFROMCAPTURE]);
    },
  );
  packaged.isPackaged = wasPackaged;
  if (previous === undefined) delete process.env.CLOAKIQ_DISABLE_STEALTH;
  else process.env.CLOAKIQ_DISABLE_STEALTH = previous;
});

test("the compiled main process still contains the four stealth markers", () => {
  const bundle = join(root, "out", "main", "index.js");
  if (!existsSync(bundle)) {
    // The unit suite must stay runnable before a build; the marker guard in
    // `npm run check:stealth` (and in CI) is what enforces this on a fresh build.
    return;
  }
  const text = readFileSync(bundle, "utf8");
  for (const marker of [
    "setContentProtection",
    "user32.dll",
    "SetWindowDisplayAffinity",
    "[CloakIQ Stealth]",
  ]) {
    assert.ok(text.includes(marker), `missing stealth marker: ${marker}`);
  }
});
