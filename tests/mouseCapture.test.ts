// Who takes the mouse: the main-process side of the mouse-capture decision,
// and the taskbar request that goes with it.
import test from "node:test";
import assert from "node:assert/strict";
import { screen } from "electron";
import { isMouseCaptured, pointerPosition, setMouseCapture, watchPointer } from "../electron/mouseCapture";
import { hideFromTaskbar } from "../electron/taskbar";
import type { BrowserWindow } from "electron";

interface FakeWindow {
  destroyed: boolean;
  opacity: number;
  visible: boolean;
  page: { x: number; y: number; width: number; height: number };
  mouse: Array<[boolean, { forward: boolean } | undefined]>;
  sent: Array<[string, unknown]>;
  taskbar: boolean[];
  sendThrows: boolean;
  taskbarThrows: boolean;
  isDestroyed(): boolean;
  getOpacity(): number;
  isVisible(): boolean;
  getContentBounds(): { x: number; y: number; width: number; height: number };
  setIgnoreMouseEvents(ignore: boolean, options?: { forward: boolean }): void;
  setSkipTaskbar(skip: boolean): void;
  webContents: { send(channel: string, payload: unknown): void };
}

function fakeWindow(): FakeWindow {
  const win: FakeWindow = {
    destroyed: false,
    opacity: 1,
    visible: true,
    page: { x: 100, y: 50, width: 700, height: 600 },
    mouse: [],
    sent: [],
    taskbar: [],
    sendThrows: false,
    taskbarThrows: false,
    isDestroyed() { return this.destroyed; },
    getOpacity() { return this.opacity; },
    isVisible() { return this.visible; },
    getContentBounds() { return this.page; },
    setIgnoreMouseEvents(ignore, options) { this.mouse.push([ignore, options]); },
    setSkipTaskbar(skip) {
      if (this.taskbarThrows) throw new Error("the shell is restarting");
      this.taskbar.push(skip);
    },
    webContents: {
      send(channel, payload) {
        if (win.sendThrows) throw new Error("the window is going away");
        win.sent.push([channel, payload]);
      },
    },
  };
  return win;
}

const asWindow = (win: FakeWindow): BrowserWindow => win as unknown as BrowserWindow;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

test("taking the mouse turns click-through off", () => {
  const win = fakeWindow();
  setMouseCapture(asWindow(win), false);
  setMouseCapture(asWindow(win), true);
  assert.deepEqual(win.mouse, [
    [true, { forward: true }],
    [false, { forward: false }],
  ]);
  assert.equal(isMouseCaptured(), true);
});

test("letting clicks through still forwards mouse moves, so the page can take the mouse back", () => {
  const win = fakeWindow();
  setMouseCapture(asWindow(win), false);
  assert.deepEqual(win.mouse, [[true, { forward: true }]]);
  assert.equal(isMouseCaptured(), false);
});

test("a hidden window never takes the mouse, and forwards nothing", () => {
  const win = fakeWindow();
  win.opacity = 0;
  setMouseCapture(asWindow(win), true);
  assert.deepEqual(win.mouse, [], "an invisible window must not swallow clicks");
  setMouseCapture(asWindow(win), false);
  assert.deepEqual(win.mouse, [[true, { forward: false }]]);
});

test("a window that is gone is left alone", () => {
  const win = fakeWindow();
  win.destroyed = true;
  setMouseCapture(asWindow(win), true);
  setMouseCapture(asWindow(win), false);
  setMouseCapture(null, true);
  assert.deepEqual(win.mouse, []);
});

test("the pointer position is relative to the page, edges excluded", () => {
  const win = fakeWindow();
  const at = (x: number, y: number) => { screen.getCursorScreenPoint = () => ({ x, y }); };

  at(150, 100);
  assert.deepEqual(pointerPosition(asWindow(win)), { inside: true, x: 50, y: 50 });
  at(100, 50);
  assert.deepEqual(pointerPosition(asWindow(win)), { inside: true, x: 0, y: 0 });
  at(99, 100);
  assert.equal(pointerPosition(asWindow(win)).inside, false);
  at(100, 49);
  assert.equal(pointerPosition(asWindow(win)).inside, false);
  at(800, 100);
  assert.deepEqual(pointerPosition(asWindow(win)), { inside: false, x: 700, y: 50 });
  at(100, 650);
  assert.equal(pointerPosition(asWindow(win)).inside, false);
});

test("the renderer is told where the pointer is, when it moves and as a heartbeat", async () => {
  const win = fakeWindow();
  setMouseCapture(asWindow(win), false);
  let cursor = { x: 150, y: 100 };
  screen.getCursorScreenPoint = () => cursor;
  const stop = watchPointer(asWindow(win), 5);

  await sleep(30);
  assert.deepEqual(win.sent, [["cloakiq:pointer", { inside: true, x: 50, y: 50, captured: false }]],
    "an unchanged pointer is reported once, not on every tick");

  cursor = { x: 90, y: 70 };
  await sleep(30);
  assert.deepEqual(win.sent.at(-1), ["cloakiq:pointer", { inside: false, x: -10, y: 20, captured: false }]);

  // Nothing has changed for longer than the heartbeat.
  const before = win.sent.length;
  await sleep(330);
  assert.ok(win.sent.length > before, "an unchanged pointer is still reported now and then");

  stop();
  const count = win.sent.length;
  cursor = { x: 400, y: 400 };
  await sleep(30);
  assert.equal(win.sent.length, count, "nothing is reported after the watch is stopped");
});

test("a hidden or destroyed window is not reported on, and a failed send is survived", async () => {
  const hidden = fakeWindow();
  hidden.opacity = 0;
  const stopHidden = watchPointer(asWindow(hidden), 5);
  const gone = fakeWindow();
  gone.destroyed = true;
  const stopGone = watchPointer(asWindow(gone), 5);
  const failing = fakeWindow();
  failing.sendThrows = true;
  const stopFailing = watchPointer(asWindow(failing), 5);
  await sleep(40);
  stopHidden(); stopGone(); stopFailing();
  assert.deepEqual(hidden.sent, []);
  assert.deepEqual(gone.sent, []);
  assert.deepEqual(failing.sent, []);
});

test("the window is kept off the taskbar", () => {
  const win = fakeWindow();
  hideFromTaskbar(asWindow(win));
  hideFromTaskbar(asWindow(win));
  assert.deepEqual(win.taskbar, [true, true]);

  const gone = fakeWindow();
  gone.destroyed = true;
  hideFromTaskbar(asWindow(gone));
  hideFromTaskbar(null);
  assert.deepEqual(gone.taskbar, []);

  const busy = fakeWindow();
  busy.taskbarThrows = true;
  assert.doesNotThrow(() => hideFromTaskbar(asWindow(busy)));
});
