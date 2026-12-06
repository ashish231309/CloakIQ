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
  getStealthStatus,
  removeStealthMode,
  safeguardVisibility,
  verifyStealthMode,
  __setNativeApiForTests,
} from "../../electron/stealth";

// The test bundle runs from a temp folder, so the repository root is the
// working directory the suite was started in.
const root = process.cwd();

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

// The same, with a fake read-back too.
function withNatives<T>(
  fn: ((hwnd: number, affinity: number) => number) | null,
  getFn: ((hwnd: number) => number | null) | null,
  body: () => T,
): T {
  __setNativeApiForTests(fn, getFn);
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
    "GetWindowDisplayAffinity",
    "[CloakIQ Stealth]",
  ]) {
    assert.ok(text.includes(marker), `missing stealth marker: ${marker}`);
  }
});

// ── The read-back ───────────────────────────────────────────────────────────

/** A fake Windows: the flag is whatever the last Set call asked for. */
function fakeWindows(hwnd: number) {
  const calls: number[] = [];
  let current = WDA_NONE;
  const win = fakeWindow(hwnd);
  return {
    win,
    calls,
    drop: () => { current = WDA_NONE; },
    set: (_h: number, affinity: number) => { calls.push(affinity); current = affinity; return 1; },
    get: () => current,
  };
}

test("the read-back confirms the window is excluded from capture", () => {
  const w = fakeWindows(101);
  withNatives(w.set, w.get, () => {
    applyStealthMode(w.win as never);
    const status = verifyStealthMode(w.win as never);
    assert.equal(status.verified, true);
    assert.equal(status.state, "verified");
    assert.equal(status.affinity, WDA_EXCLUDEFROMCAPTURE);
    assert.equal(status.contentProtection, true);
    assert.ok(status.detail.includes("0x11"));
    assert.deepEqual(getStealthStatus(), status);
  });
  assert.deepEqual(w.calls, [WDA_EXCLUDEFROMCAPTURE], "reading the flag back applies nothing");
});

test("the older WDA_MONITOR flag counts as verified", () => {
  const w = fakeWindows(102);
  withNatives(w.set, () => WDA_MONITOR, () => {
    applyStealthMode(w.win as never);
    const status = verifyStealthMode(w.win as never);
    assert.equal(status.verified, true);
    assert.equal(status.affinity, WDA_MONITOR);
  });
});

test("a lost flag is applied once more — and never a third time", () => {
  const w = fakeWindows(103);
  withNatives(w.set, w.get, () => {
    applyStealthMode(w.win as never);
    w.drop();
    const first = verifyStealthMode(w.win as never);
    assert.equal(first.verified, true, "re-applied and confirmed");
    assert.ok(first.detail.includes("after re-applying"));
    assert.deepEqual(w.calls, [WDA_EXCLUDEFROMCAPTURE, WDA_EXCLUDEFROMCAPTURE]);

    w.drop();
    const second = verifyStealthMode(w.win as never);
    assert.equal(second.verified, false);
    assert.equal(second.state, "unverified");
    assert.deepEqual(w.calls, [WDA_EXCLUDEFROMCAPTURE, WDA_EXCLUDEFROMCAPTURE], "no third native call");
  });
});

test("a flag that stays off after re-applying is reported, not retried", () => {
  const calls: number[] = [];
  const win = fakeWindow(104);
  withNatives(
    (_h, affinity) => { calls.push(affinity); return 1; },
    () => WDA_NONE,
    () => {
      applyStealthMode(win as never);
      const first = verifyStealthMode(win as never);
      assert.equal(first.verified, false);
      assert.equal(first.state, "unverified");
      const second = verifyStealthMode(win as never);
      assert.equal(second.verified, false);
    },
  );
  assert.deepEqual(calls, [WDA_EXCLUDEFROMCAPTURE, WDA_EXCLUDEFROMCAPTURE]);
});

test("the flag being lifted on purpose is not treated as a failure", () => {
  const w = fakeWindows(105);
  withNatives(w.set, w.get, () => {
    applyStealthMode(w.win as never);
    removeStealthMode(w.win as never);
    const status = verifyStealthMode(w.win as never);
    assert.equal(status.verified, false);
    assert.ok(status.detail.includes("warm-up"));
  });
  assert.deepEqual(w.calls, [WDA_EXCLUDEFROMCAPTURE, WDA_NONE], "nothing was re-applied");
});

test("when the flag cannot be read the status says so and nothing is re-applied", () => {
  const calls: number[] = [];
  const win = fakeWindow(106);
  withNatives(
    (_h, affinity) => { calls.push(affinity); return 1; },
    () => null,
    () => {
      applyStealthMode(win as never);
      const status = verifyStealthMode(win as never);
      assert.equal(status.state, "unreadable");
      assert.equal(status.verified, false);
      assert.equal(status.affinity, null);
      assert.equal(status.supported, true);
    },
  );
  assert.deepEqual(calls, [WDA_EXCLUDEFROMCAPTURE]);
});

test("content protection being off is not verified, whatever the flag says", () => {
  const w = fakeWindows(107);
  (w.win as unknown as { isContentProtected: () => boolean }).isContentProtected = () => false;
  withNatives(w.set, w.get, () => {
    applyStealthMode(w.win as never);
    const status = verifyStealthMode(w.win as never);
    assert.equal(status.verified, false);
    assert.equal(status.contentProtection, false);
  });
  assert.deepEqual(w.win.protection, [true, true], "Electron's baseline was refreshed once");
});

test("reading the flag back is a Windows-only feature", () => {
  const win = fakeWindow(108);
  Object.defineProperty(process, "platform", { value: "darwin", configurable: true });
  try {
    withNatives(() => 1, () => WDA_EXCLUDEFROMCAPTURE, () => {
      applyStealthMode(win as never);
      const status = verifyStealthMode(win as never);
      assert.equal(status.state, "unsupported");
      assert.equal(status.supported, false);
      assert.equal(status.contentProtection, true);
    });
  } finally {
    Object.defineProperty(process, "platform", { value: "win32", configurable: true });
  }
});

test("the development escape hatch is reported, never re-applied", () => {
  const previous = process.env.CLOAKIQ_DISABLE_STEALTH;
  const packaged = app as { isPackaged: boolean };
  const wasPackaged = packaged.isPackaged;
  const calls: number[] = [];
  const win = fakeWindow(109);
  packaged.isPackaged = false;
  process.env.CLOAKIQ_DISABLE_STEALTH = "1";
  try {
    withNatives((_h, affinity) => { calls.push(affinity); return 1; }, () => WDA_NONE, () => {
      const status = verifyStealthMode(win as never);
      assert.equal(status.verified, false);
      assert.ok(status.detail.includes("development build"));
    });
  } finally {
    packaged.isPackaged = wasPackaged;
    if (previous === undefined) delete process.env.CLOAKIQ_DISABLE_STEALTH;
    else process.env.CLOAKIQ_DISABLE_STEALTH = previous;
  }
  assert.deepEqual(calls, []);
  assert.deepEqual(win.protection, []);
});
