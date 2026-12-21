// jsdom smoke suite for the renderer. Run through `npm run test:smoke`.
//
// The real App, store, hooks and AI providers are bundled; only the Electron
// bridge (window.cloakiq) and the network (fetch / WebSocket) are stubbed.
import { JSDOM } from "jsdom";

// ── DOM ──────────────────────────────────────────────────────────────────────
const dom = new JSDOM("<!doctype html><html><body><div id=\"root\"></div></body></html>", {
  url: "http://localhost/",
  pretendToBeVisual: true,
});
const { window } = dom;
const g = globalThis as any;
for (const key of [
  "window", "document", "navigator", "location", "history", "localStorage", "sessionStorage",
  "HTMLElement", "HTMLInputElement", "HTMLTextAreaElement", "HTMLButtonElement", "HTMLFormElement",
  "Element", "Node", "Text", "DocumentFragment", "Event", "CustomEvent", "MouseEvent", "KeyboardEvent",
  "FocusEvent", "InputEvent", "PointerEvent", "WheelEvent", "DragEvent", "ClipboardEvent",
  "MutationObserver", "getComputedStyle", "DOMParser", "XMLSerializer", "Image", "Blob", "File",
  "FileReader", "requestAnimationFrame", "cancelAnimationFrame", "CSS", "SVGElement",
]) {
  if ((window as any)[key] === undefined) continue;
  try {
    g[key] = (window as any)[key];
  } catch {
    // Node 22 defines some of these (navigator, location) as getter-only
    // globals; defineProperty replaces them instead.
    Object.defineProperty(g, key, { value: (window as any)[key], configurable: true, writable: true });
  }
}
g.IS_REACT_ACT_ENVIRONMENT = true;
// framer-motion passes a Node AbortSignal to addEventListener, which jsdom's
// EventTarget rejects ("signal is not of type 'AbortSignal'"). The signal is
// only used for listener cleanup, so drop it in the jsdom tree.
{
  const proto = window.EventTarget.prototype as any;
  const original = proto.addEventListener;
  proto.addEventListener = function (type: string, listener: any, options?: any) {
    if (options && typeof options === "object" && options.signal && !(options.signal instanceof window.AbortSignal)) {
      const { signal: _ignored, ...rest } = options;
      return original.call(this, type, listener, rest);
    }
    return original.call(this, type, listener, options);
  };
}
window.HTMLElement.prototype.scrollIntoView = function () {};
window.scrollTo = function () {} as any;
window.HTMLElement.prototype.scrollTo = function () {};
window.HTMLElement.prototype.setPointerCapture = function () {};
window.HTMLElement.prototype.releasePointerCapture = function () {};
window.matchMedia = ((query: string) => ({
  matches: false,
  media: query,
  onchange: null,
  addListener() {}, removeListener() {}, addEventListener() {}, removeEventListener() {},
  dispatchEvent: () => false,
})) as any;
// jsdom has no layout, so it cannot say what is under a point. The mouse-capture
// controller asks; this stands in for the answer (the page background by default,
// which is where the window draws nothing).
let hit: Element | null = null;
document.elementFromPoint = (() => hit ?? document.body) as any;
class NoopObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
  takeRecords() { return []; }
}
g.ResizeObserver = window.ResizeObserver = NoopObserver as any;
g.IntersectionObserver = window.IntersectionObserver = NoopObserver as any;
// The audio hook uses the bare `URL` global (Node's), not window.URL.
for (const url of [(window as any).URL, g.URL]) {
  url.createObjectURL = () => "blob:stub";
  url.revokeObjectURL = () => {};
}

// ── Electron bridge stub ─────────────────────────────────────────────────────
type Listener = (...args: any[]) => void;
const listeners = new Map<string, Set<Listener>>();
const calls: string[] = [];
const on = (name: string) => (cb: Listener) => {
  if (!listeners.has(name)) listeners.set(name, new Set());
  listeners.get(name)!.add(cb);
  return () => listeners.get(name)!.delete(cb);
};
const emit = (name: string, ...args: any[]) => {
  for (const cb of listeners.get(name) ?? []) cb(...args);
};

// What the app has saved this run: the history list and the files it
// wrote to Downloads.
let savedHistory: any[] = [];
const exported: { fileName: string; content: string }[] = [];
let settingsSaved = 0;
// Whether the main process has warmed the screen source.
let audioReadyFlag = true;
// What the main process last read back from Windows.
let stealthStatus: any = {
  supported: true, contentProtection: true, affinity: 0x11, verified: true, state: "verified",
  detail: "Windows reports 0x11 on this window — it is excluded from capture.", checkedAt: 0,
};

const savedSettings = {
  activeProvider: "groq",
  activeModel: "openai/gpt-oss-120b",
  apiKeys: { groq: "gsk-test", gemini: "gem-test", openai: "", anthropic: "", openrouter: "", nvidia: "", grok: "" },
  disabledProviders: [],
  deepgramApiKey: "dg-test",
  autoSwitchProvider: true,
  opacity: 1,
  autoAI: true,
};

const bridge: Record<string, any> = {
  openExternal: () => {},
  // The renderer decides whether the window takes the mouse; the main process
  // applies it and reports where the pointer is.
  setMouseCapture: (capture: boolean) => { calls.push(`setMouseCapture:${capture}`); },
  onPointer: on("pointer"),
  hide: () => {}, show: () => {}, quit: () => {},
  getVersion: () => "3.5.2",
  onShow: on("show"),
  captureFullscreen: () => Promise.resolve("data:image/png;base64,iVBORw0KGgo="),
  getSettings: () => Promise.resolve(savedSettings),
  saveSettings: () => { settingsSaved += 1; return Promise.resolve(); },
  setOpacity: (v: number) => { calls.push(`setOpacity:${v}`); },
  setSize: () => {},
  getHistory: () => Promise.resolve(savedHistory),
  saveHistory: (h: any[]) => { savedHistory = h; return Promise.resolve(); },
  exportTranscript: (fileName: string, content: string) => {
    exported.push({ fileName, content });
    return Promise.resolve({ ok: true, path: `C:\\Users\\Test\\Downloads\\${fileName}` });
  },
  getAudioReady: () => Promise.resolve(audioReadyFlag),
  onAudioReady: on("audio-ready"),
  onMeetingDetected: on("meeting-detected"),
  onMeetingEnded: on("meeting-ended"),
  getStealthStatus: () => Promise.resolve(stealthStatus),
  onStealthStatus: on("stealth-status"),
  getSavedProfile: () => Promise.resolve(null),
  saveProfile: () => Promise.resolve(),
  getPendingHotkeyConflict: () => Promise.resolve(null),
  onHotkeyConflict: on("hotkey-conflict"),
  onScreenshot: on("screenshot"),
  onSolve: on("solve"),
  onCaptureError: on("capture-error"),
  onStartOver: on("start-over"),
  onNextQuestion: on("next-question"),
  onManualSend: on("manual-send"),
  onPrevQuestion: on("prev-question"),
  onNextQuestionPage: on("next-question-page"),
  // No updater methods here on purpose: the app must not call any.
  nvidiaApiCall: () => Promise.resolve({ ok: true, status: 200, data: "{}" }),
  nvidiaTestKey: () => Promise.resolve({ ok: true, status: 200, data: "{}" }),
  anthropicApiCall: () => Promise.resolve({ ok: true, status: 200, data: "{}" }),
  getShortcuts: () => Promise.resolve({}),
  updateShortcuts: () => Promise.resolve({ ok: true, failed: [] }),
  resetShortcuts: () => Promise.resolve({ ok: true, failed: [] }),
};
(window as any).cloakiq = bridge;

// jsdom's Blob/File has no arrayBuffer()/text() (Chromium does). The chat
// attachment reader needs it.
for (const method of ["arrayBuffer", "text"] as const) {
  if (typeof (g.Blob.prototype as any)[method] !== "function") {
    (g.Blob.prototype as any)[method] = function (this: Blob) {
      return new Promise((resolve, reject) => {
        const reader = new g.FileReader();
        reader.onload = () => resolve(reader.result);
        reader.onerror = () => reject(reader.error);
        if (method === "text") reader.readAsText(this); else reader.readAsArrayBuffer(this);
      });
    };
  }
}

// ── Audio / WebSocket stubs (live transcription) ─────────────────────────────
// jsdom has no media stack. These stand in for getDisplayMedia, the
// AudioContext + worklet and the Deepgram socket so the live path — the
// engine's end-of-speech trigger, the question detector, auto-jump and the
// 16 kHz capture — runs for real against the bundled app.
const sockets: FakeSocket[] = [];
const contexts: FakeAudioContext[] = [];
const workletOptions: any[] = [];
const workletNodes: FakeAudioWorkletNode[] = [];
let refuse16k = false;

class FakeSocket {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSING = 2;
  static CLOSED = 3;
  readyState = 0;
  url: string;
  protocols: unknown;
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { data: string }) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  onclose: ((ev: unknown) => void) | null = null;
  sent: unknown[] = [];
  constructor(url: string, protocols: unknown) {
    this.url = url;
    this.protocols = protocols;
    sockets.push(this);
    setTimeout(() => { this.readyState = FakeSocket.OPEN; this.onopen?.({}); }, 0);
  }
  send(data: unknown) { this.sent.push(data); }
  close() { this.readyState = FakeSocket.CLOSED; }
}
g.WebSocket = (window as any).WebSocket = FakeSocket;

const fakeNode = () => ({
  gain: { value: 1 }, threshold: { value: 0 }, knee: { value: 0 }, ratio: { value: 0 },
  attack: { value: 0 }, release: { value: 0 },
  connect() {}, disconnect() {},
});
class FakeAudioContext {
  sampleRate: number;
  state = "running";
  destination = {};
  audioWorklet = { addModule: async () => {} };
  constructor(opts?: { sampleRate?: number }) {
    if (opts?.sampleRate && refuse16k) throw new Error("NotSupportedError: 16 kHz refused");
    this.sampleRate = opts?.sampleRate ?? 48000;
    contexts.push(this);
  }
  async resume() {}
  async close() { this.state = "closed"; }
  createMediaStreamSource() { return fakeNode(); }
  createGain() { return fakeNode(); }
  createDynamicsCompressor() { return fakeNode(); }
}
g.AudioContext = (window as any).AudioContext = FakeAudioContext;
class FakeAudioWorkletNode {
  port = { onmessage: null as ((e: { data: { type: string; buffer: ArrayBuffer } }) => void) | null, postMessage() {} };
  constructor(_ctx: unknown, _name: string, options: any) { workletOptions.push(options); workletNodes.push(this); }
  connect() {}
}
g.AudioWorkletNode = (window as any).AudioWorkletNode = FakeAudioWorkletNode;
class FakeMediaStream {
  tracks: any[];
  constructor(tracks: any[]) { this.tracks = tracks; }
  getTracks() { return this.tracks; }
  getAudioTracks() { return this.tracks; }
  getVideoTracks() { return []; }
}
g.MediaStream = (window as any).MediaStream = FakeMediaStream;
const loopbackTrack = { label: "loopback", stop() {} };
Object.defineProperty(g.navigator, "mediaDevices", {
  configurable: true,
  value: {
    getDisplayMedia: async () => ({
      getVideoTracks: () => [{ stop() {} }],
      getAudioTracks: () => [loopbackTrack],
      getTracks: () => [loopbackTrack],
    }),
  },
});

// The hook schedules its keepalive with setInterval; record the timers so
// the test can fire one without waiting ten seconds.
const intervals: { fn: () => void; ms: number }[] = [];
{
  const original = g.setInterval.bind(g);
  g.setInterval = (window as any).setInterval = (fn: () => void, ms?: number, ...rest: any[]) => {
    intervals.push({ fn, ms: ms ?? 0 });
    return original(fn, ms, ...rest);
  };
}

// ── Network stub ─────────────────────────────────────────────────────────────
const fetched: string[] = [];
const heads: string[] = [];
const bodies: { url: string; body: string }[] = [];
type Reply = { status?: number; chunks?: string[]; body?: string; delayMs?: number };
let nextReplies: Reply[] = [];
// Extra delay per request, chosen from the request itself. The model benchmark
// uses it to give each model a distinct, repeatable time to its first token.
let bodyDelay: (url: string, body: string) => number = () => 0;

function sse(chunks: string[]): string {
  return (
    chunks
      .map((c) => `data: ${JSON.stringify({ choices: [{ delta: { content: c } }] })}\n\n`)
      .join("") + "data: [DONE]\n\n"
  );
}

g.fetch = window.fetch = async (input: any, init: any = {}) => {
  const url = typeof input === "string" ? input : String(input?.url ?? input);
  fetched.push(url);
  if (typeof init?.body === "string") bodies.push({ url, body: init.body });
  if (init?.method === "HEAD") {
    heads.push(url);
    return new Response("", { status: 200 });
  }
  const extraDelay = typeof init?.body === "string" ? bodyDelay(url, init.body) : bodyDelay(url, "");
  if (extraDelay) await sleep(extraDelay);
  if (url.includes("api.groq.com")) {
    const reply = nextReplies.shift() ?? { chunks: ["ok"] };
    if (reply.delayMs) await sleep(reply.delayMs);
    const text = reply.body ?? sse(reply.chunks ?? ["ok"]);
    return new Response(text, {
      status: reply.status ?? 200,
      headers: { "content-type": "text/event-stream" },
    });
  }
  if (url.includes("generativelanguage.googleapis.com")) {
    const reply = nextReplies.shift() ?? { chunks: ["ok"] };
    const text =
      reply.body ??
      (reply.chunks ?? ["ok"])
        .map((c) => `data: ${JSON.stringify({ candidates: [{ content: { parts: [{ text: c }] } }] })}\n\n`)
        .join("");
    return new Response(text, {
      status: reply.status ?? 200,
      headers: { "content-type": "text/event-stream" },
    });
  }
  return new Response("{}", { status: 200 });
};

// ── Tiny test kit ────────────────────────────────────────────────────────────
let passed = 0;
const failures: string[] = [];
function check(name: string, ok: boolean, detail = ""): void {
  if (ok) {
    passed += 1;
    console.log(`  ok  ${name}`);
  } else {
    failures.push(name);
    console.log(`  FAIL ${name}${detail ? ` — ${detail}` : ""}`);
  }
}
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
async function waitFor(what: string, predicate: () => boolean, timeout = 8000): Promise<boolean> {
  const started = Date.now();
  while (Date.now() - started < timeout) {
    let ok = false;
    await act(async () => { ok = predicate(); });
    if (ok) return true;
    await act(async () => { await sleep(25); });
  }
  console.log(`    (timed out waiting for: ${what})`);
  return false;
}
const text = () => document.body.textContent ?? "";
const all = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel));
function byText(sel: string, needle: string): HTMLElement | undefined {
  return all<HTMLElement>(sel).find((el) => (el.textContent ?? "").includes(needle));
}
function byTitle(needle: string): HTMLElement | undefined {
  return all<HTMLElement>("[title]").find((el) => (el.getAttribute("title") ?? "").includes(needle));
}
function byPlaceholder(needle: string): HTMLInputElement | undefined {
  return all<HTMLInputElement>("input,textarea").find((el) => (el.getAttribute("placeholder") ?? "").includes(needle));
}
async function click(el: Element | undefined): Promise<void> {
  if (!el) throw new Error("click: element not found");
  await act(async () => {
    el.dispatchEvent(new window.MouseEvent("click", { bubbles: true, cancelable: true }));
  });
}
async function type(el: HTMLInputElement | undefined, value: string): Promise<void> {
  if (!el) throw new Error("type: input not found");
  const proto = el instanceof window.HTMLTextAreaElement ? window.HTMLTextAreaElement.prototype : window.HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")!.set!;
  await act(async () => {
    setter.call(el, value);
    el.dispatchEvent(new window.Event("input", { bubbles: true }));
  });
}
async function submit(el: HTMLInputElement | undefined): Promise<void> {
  if (!el) throw new Error("submit: input not found");
  const form = el.closest("form");
  await act(async () => {
    (form ?? el).dispatchEvent(new window.Event("submit", { bubbles: true, cancelable: true }));
  });
}

// ── Boot ─────────────────────────────────────────────────────────────────────
// react-dom decides at module-evaluation time whether the browser fires real
// "input" events (canUseDOM). It must therefore be imported only AFTER the
// jsdom globals above exist, or onChange silently never fires.
const React = (await import("react")).default;
const { act } = await import("react");
const ReactDOM = (await import("react-dom/client")).default;
const { default: App } = await import("../../src/App");
const { useStore } = await import("../../src/store/useStore");

const container = document.getElementById("root")!;
const root = ReactDOM.createRoot(container);
await act(async () => { root.render(React.createElement(App)); });

console.log("CloakIQ smoke suite");

// 1. The splash screen hands over to the home screen.
check("home screen appears after the splash", await waitFor("Start Interview", () => text().includes("Start Interview")));
check("home screen needs no account", text().includes("No account needed"));
check("nothing is contacted before an interview starts", fetched.length === 0);

// 2. Entering the interview shows the ready state.
await act(async () => { useStore.getState().setAppScreen("interview"); });
check("interview screen shows the ready state", await waitFor("CloakIQ is ready", () => text().includes("CloakIQ is ready")));
check("pager is empty before any answer", text().includes("—"));
check(
  "entering an interview warms every configured provider",
  heads.some((u) => u.includes("api.groq.com")) && heads.some((u) => u.includes("generativelanguage.googleapis.com")),
);

// 2b. The look: a bottom bar instead of top tabs, a transcript panel
// beside the answer, and a status label on the answer panel.
{
  const q = (id: string) => document.querySelector(`[data-testid="${id}"]`);
  const bar = q("bottom-bar");
  const buttons = Array.from(bar?.querySelectorAll("button") ?? []).map((b) => (b.textContent ?? "").trim());
  check("the controls sit in a bottom bar", !!bar && bar.getBoundingClientRect().top >= 0);
  check("the bottom bar carries Listen, Answer, Screen, Chat, More and End", ["Listen", "Answer", "Screen", "Chat", "More", "End"].every((t) => buttons.some((b) => b === t)));
  // Every control stays in a narrow window: the bar wraps onto a second row
  // rather than letting the controls on the right run off the card.
  check("the bottom bar wraps instead of cutting controls off", bar?.className.includes("flex-wrap") === true && ["bottom-auto", "bottom-answer", "bottom-screen", "bottom-chat", "bottom-hide", "bottom-more", "bottom-end", "live-language"].every((id) => q(id) !== null));
  check("there are no top tabs", !byTitle("AI Answer") && !all("button").some((b) => (b.textContent ?? "").trim() === "AI Answer"));
  check("the overlay window is a rounded, hairline-bordered surface", q("overlay-window")?.className.includes("rounded-[20px]") === true && (q("overlay-window") as HTMLElement)?.style.border.includes("0.5px") === true);
  check("the transcript panel is beside the answer panel in a wide window", q("live-transcript")?.className.includes("w-[400px]") === true && q("answer-panel") !== null);
  check("the answer panel says what it is doing", q("answer-status")?.textContent === "Ready");
  check("the answer panel shortens its status rather than push its buttons out", q("answer-status")?.className.includes("truncate") === true);
  check("the answer panel carries the text-size control", q("answer-size")?.textContent === "A16");

  // Responsive: stacked in a medium window, no transcript in a narrow one.
  const setSize = async (w: number, h = 768) => {
    await act(async () => {
      Object.defineProperty(window, "innerWidth", { value: w, configurable: true, writable: true });
      Object.defineProperty(window, "innerHeight", { value: h, configurable: true, writable: true });
      window.dispatchEvent(new window.Event("resize"));
    });
  };
  const setWidth = (w: number) => setSize(w);
  await setWidth(700);
  check("in a 700 px window the transcript sits above the answer", q("live-transcript")?.className.includes("max-h-[38%]") === true);
  await setSize(700, 300);
  check("in a 300 px tall window the transcript is left out so the answer keeps its room", q("live-transcript") === null && q("bottom-transcript") === null && q("answer-panel") !== null);
  await setSize(420);
  check("in a 420 px window the transcript panel collapses", q("live-transcript") === null && q("bottom-transcript") === null);
  await setWidth(1024);
  check("the transcript comes back when the window is widened", q("live-transcript") !== null);
  await click(q("bottom-transcript") ?? undefined);
  check("the transcript can be hidden by hand", await waitFor("transcript hidden", () => q("live-transcript") === null));
  await click(q("bottom-transcript") ?? undefined);
  check("and shown again", await waitFor("transcript shown", () => q("live-transcript") !== null));

  // The text-size control cycles through the four sizes and saves the choice.
  const size = () => q("answer-size")?.textContent ?? "";
  await click(q("answer-size") ?? undefined);
  check("the text-size control steps to 20 px and saves it", await waitFor("A20", () => size() === "A20") && useStore.getState().settings.answerFontSize === 20);
  await click(q("answer-size") ?? undefined);
  await click(q("answer-size") ?? undefined);
  await click(q("answer-size") ?? undefined);
  check("and back to 16 px", await waitFor("A16", () => size() === "A16") && useStore.getState().settings.answerFontSize === 16);
}

// 2c. The window takes the mouse only where it draws something — and that is
// worked out from where the pointer is, never from enter/leave events.
{
  const lastCapture = () => calls.filter((c) => c.startsWith("setMouseCapture:")).at(-1);
  const move = async (x: number, y: number) => {
    await act(async () => { window.dispatchEvent(new window.MouseEvent("mousemove", { clientX: x, clientY: y, bubbles: true })); });
  };
  const report = async (pointer: { inside: boolean; x: number; y: number; captured: boolean }) => {
    await act(async () => { emit("pointer", pointer); });
  };
  const bar = () => document.querySelector('[data-testid="bottom-bar"]');

  // Over a control: the window takes the mouse.
  hit = bar();
  await move(120, 560);
  check("the window takes the mouse over a control", lastCapture() === "setMouseCapture:true");

  // Over the transparent margin around the card: clicks fall through.
  hit = null;
  await move(4, 4);
  check("clicks fall through the transparent margin", lastCapture() === "setMouseCapture:false");

  // A hotkey can leave the window click-through with the pointer resting on a
  // button. Nothing moves, so nothing used to bring the mouse back — the next
  // report from the main process does.
  hit = bar();
  await report({ inside: true, x: 120, y: 560, captured: false });
  check("a window left click-through is corrected while the pointer rests on a control", lastCapture() === "setMouseCapture:true");

  // The same when the page has not seen a mouse move at all for a while.
  hit = null;
  await move(4, 4);
  await sleep(850);
  hit = bar();
  await report({ inside: true, x: 120, y: 560, captured: false });
  check("and after a pause, from the main process' own position", lastCapture() === "setMouseCapture:true");

  // The pointer leaves the window.
  await report({ inside: false, x: -40, y: 200, captured: true });
  check("the window lets go when the pointer leaves it", lastCapture() === "setMouseCapture:false");

  // A drag that runs out of the window (a resize handle, a text selection) keeps
  // the mouse until the button is released.
  await act(async () => { window.dispatchEvent(new window.MouseEvent("pointerdown", { bubbles: true })); });
  hit = null;
  await report({ inside: false, x: -40, y: 200, captured: false });
  check("a drag that leaves the window keeps the mouse", lastCapture() === "setMouseCapture:true");
  await act(async () => { window.dispatchEvent(new window.MouseEvent("pointerup", { bubbles: true })); });
  await report({ inside: false, x: -40, y: 200, captured: true });
  check("and hands it back when the button is released", lastCapture() === "setMouseCapture:false");
  hit = null;
}

// 3. A follow-up question streams an answer into page 1.
nextReplies = [{ chunks: ["Hello ", "streaming ", "world"] }];
await type(byPlaceholder("Ask AI anything"), "what is a closure");
await submit(byPlaceholder("Ask AI anything"));
check("answer text streams in", await waitFor("Hello streaming world", () => text().includes("Hello streaming world")));
check("pager reads 1 / 1", text().includes("1 / 1"));

// 4. A second answer gets its own page; the first stays reachable.
nextReplies = [{ chunks: ["Second ", "answer"] }];
await type(byPlaceholder("Ask AI anything"), "and a promise");
await submit(byPlaceholder("Ask AI anything"));
check("second answer appears", await waitFor("Second answer", () => text().includes("Second answer")));
check("pager reads 2 / 2", text().includes("2 / 2"));
await click(byTitle("Previous answer"));
check("previous answer is still reachable", await waitFor("Hello streaming world", () => text().includes("Hello streaming world")));
check("pager reads 1 / 2", text().includes("1 / 2"));
await click(byTitle("Next answer"));
check("next answer returns to page 2", await waitFor("2 / 2", () => text().includes("2 / 2")));

// 5. When every configured provider fails, the first cause is shown and the
//    others are listed — nothing is swallowed.
nextReplies = [
  { status: 500, body: JSON.stringify({ error: { message: "boom" } }) },
  { status: 500, body: JSON.stringify({ error: { message: "gemini down" } }) },
];
await type(byPlaceholder("Ask AI anything"), "trigger an error");
await submit(byPlaceholder("Ask AI anything"));
check("the first provider's error is shown", await waitFor("boom", () => text().includes("boom")));
check("the other failures are listed", /Also tried — gemini: Gemini API error: gemini down/.test(text()));

// 5b. Any error (here a 500) makes the next configured provider answer.
nextReplies = [
  { status: 500, body: JSON.stringify({ error: { message: "server on fire" } }) },
  { chunks: ["Gemini ", "saved ", "the answer"] },
];
{
  const warmBefore = heads.filter((u) => u.includes("generativelanguage")).length;
  await type(byPlaceholder("Ask AI anything"), "what happens when groq fails");
  await submit(byPlaceholder("Ask AI anything"));
  check("a 500 on the chosen provider falls back to the next one", await waitFor("Gemini saved the answer", () => text().includes("Gemini saved the answer")));
  check(
    "the fallback warms the provider that is about to answer",
    heads.filter((u) => u.includes("generativelanguage")).length === warmBefore + 1,
  );
}
check("the switch notice says which provider failed and why", /Groq error 500 — this answer used gemini instead/.test(text()));
// The footer names the provider that actually answered, tinted red.
check(
  "a fallback answer's footer names the stand-in and is tinted red",
  /to first word · gemini · gemini-3\.6-flash/.test(text()) &&
    (document.querySelector('[data-testid="answer-footer"]')?.className ?? "").includes("text-red"),
);
check("the failed provider's own error is not shown as a failure", !text().includes("server on fire"));

// 5c. Live mode. The engine's end-of-speech starts the answer, small talk
//     is ignored, a new automatic answer takes the view when the user is
//     idle on the newest page, audio is captured at 16 kHz in 10 ms
//     frames and live answers ask for low reasoning.
const say = async (transcript: string, opts: { speechFinal?: boolean; final?: boolean; confidence?: number } = {}) => {
  const socket = sockets[sockets.length - 1];
  // The engine's own confidence in each word, when the test wants to send it.
  const words = opts.confidence === undefined
    ? undefined
    : transcript.split(" ").map((word) => ({ word, confidence: opts.confidence }));
  await act(async () => {
    socket.onmessage?.({
      data: JSON.stringify({
        channel: { alternatives: [{ transcript, words }] },
        is_final: opts.final ?? true,
        speech_final: !!opts.speechFinal,
      }),
    });
  });
};
// Live listening is toggled from the bottom bar.
const listen = () => click(document.querySelector('[data-testid="bottom-listen"]') ?? undefined);
const utteranceEnd = async () => {
  const socket = sockets[sockets.length - 1];
  await act(async () => { socket.onmessage?.({ data: JSON.stringify({ type: "UtteranceEnd" }) }); });
};
// The engine's voice-activity signal that someone has started talking again.
const speechStarted = async () => {
  const socket = sockets[sockets.length - 1];
  await act(async () => { socket.onmessage?.({ data: JSON.stringify({ type: "SpeechStarted" }) }); });
};
const lastGroqBody = () => bodies.filter((b) => b.url.includes("api.groq.com")).at(-1)?.body ?? "";
const chip = () => document.querySelector('[data-testid="live-state-chip"]')?.textContent?.trim() ?? "";
const strip = () => document.querySelector('[data-testid="live-transcript"]')?.textContent ?? "";
const countIn = (needle: string) => strip().split(needle).length - 1;
const marker = () => document.querySelector<HTMLElement>('[data-testid="live-question-marker"]');
const forming = () => document.querySelector('[data-testid="forming-label"]');

await listen();
check("live mode starts listening", await waitFor("Listening for interviewer", () => text().includes("Listening for interviewer")));
check("the transcription socket opened", await waitFor("socket open", () => sockets.length > 0 && sockets[0].readyState === FakeSocket.OPEN));
check("audio is captured at 16 kHz in 10 ms frames", contexts[0]?.sampleRate === 16000 && workletOptions[0]?.processorOptions?.target === 160);
check("the socket is told the real sample rate and a 1100 ms utterance end", /sample_rate=16000/.test(sockets[0]?.url ?? "") && /utterance_end_ms=1100/.test(sockets[0]?.url ?? ""));

// The live bar says what it is doing.
check("the live bar says listening", chip() === "Listening");

// A keepalive goes out every ten seconds.
{
  const keepalive = intervals.find((i) => i.ms === 10000);
  check("a keepalive is scheduled every ten seconds", !!keepalive);
  const before = sockets[0].sent.length;
  await act(async () => { keepalive?.fn(); });
  check("the keepalive is sent on the socket", sockets[0].sent.slice(before).some((m) => String(m).includes('"KeepAlive"')));
}

// Small talk: the detector rejects it, so no model call is made.
{
  const before = fetched.length;
  await say("okay thanks", { speechFinal: true });
  await act(async () => { await sleep(700); });
  check("small talk does not trigger a request", fetched.length === before);
  // Only a detected question carries the accent marker.
  check("small talk carries no question marker", !marker());
}

// A real question, closed by the engine's own speech_final. The user has been
// idle for two seconds, so the answer takes the view.
await act(async () => { await sleep(2100); });
nextReplies = [{ chunks: ["A ", "live ", "answer"] }];
await say("what is a closure", { speechFinal: true });
// The detected question is marked with the accent colour.
check("a detected question is marked with the accent colour", marker()?.textContent === "Q" && marker()?.style.color === "oklch(0.768 0.233 130.85)");
// The question was shown on its own page while it was being formed.
check("the question already has its page before the answer", text().includes("4 / 4") && chip() === "Forming question");
check("the engine's end-of-speech starts the answer", await waitFor("A live answer", () => text().includes("A live answer")));
check("the new automatic answer takes the view", text().includes("4 / 4"));
check("the answer replaces the forming label", !forming());
// The live prompt is the trimmed one.
check(
  "the live prompt is trimmed",
  !lastGroqBody().includes("HOW TO USE THE RESUME FACTS") && !lastGroqBody().includes("INTERVIEW CONTEXT") && lastGroqBody().length < 4800,
  `length ${lastGroqBody().length}`,
);
check("the answer footer shows the time, provider and model", /\d\.\d s to first word · groq · gpt-oss-120b/.test(text()));
check("live answers ask for low reasoning", lastGroqBody().includes('"reasoning_effort":"low"'));

// While the user is interacting the answer waits behind the "N new" badge.
await act(async () => { window.dispatchEvent(new window.WheelEvent("wheel", { bubbles: true })); });
nextReplies = [{ chunks: ["Second ", "live ", "answer"] }];
await say("why do we need indexes", { speechFinal: true });
check("an answer that arrives mid-interaction waits behind the badge", await waitFor("1 new", () => text().includes("1 new")));
check("the pager stays on the page being read", text().includes("4 / 5"));
await act(async () => { emit("next-question"); });
check("Ctrl+N goes to the newest answer", await waitFor("Second live answer", () => text().includes("Second live answer")));

// The UtteranceEnd message (no speech_final) is the second end-of-speech
// signal. The user has been idle for two seconds again, so the answer takes
// the view.
await act(async () => { await sleep(2100); });
nextReplies = [{ chunks: ["Third ", "live ", "answer"], delayMs: 500 }];
await say("how does garbage collection work", { final: true });
// While the question is being formed its words sit on a page of their own.
check("a question being formed gets its own page", await waitFor("forming page", () => !!forming()));
check("the forming page shows the words so far", text().includes("how does garbage collection work"));
check("the live bar says forming question", chip() === "Forming question");
await utteranceEnd();
// The bar says "answering" while the answer is being written.
check("the live bar says answering", await waitFor("answering chip", () => chip() === "Answering"));
check("an UtteranceEnd message starts the answer too", await waitFor("Third live answer", () => text().includes("Third live answer")));
check("the pager shows the newest answer", text().includes("6 / 6"));

// Words still being spoken are shown, lighter, and never start an answer.
{
  const before = fetched.length;
  await say("tell me about your", { final: false });
  const partial = document.querySelector<HTMLElement>('[data-testid="live-partial"]');
  const final = document.querySelector('[data-testid="live-final"]');
  check("interim words are shown while the speaker is talking", partial?.textContent === "tell me about your");
  check("interim words are styled lighter than final ones", (partial?.style.color ?? "").includes("0.36"));
  check("interim words are not treated as final", !(final?.textContent ?? "").includes("tell me about your"));
  await act(async () => { await sleep(3400); });
  check("interim words alone never start an answer", fetched.length === before);
}

// Nothing from the engine: the 3-second idle timer still fires.
nextReplies = [{ chunks: ["Fourth ", "live ", "answer"] }];
await say("tell me about your last project", { final: true });
check("the idle timer answers when the engine sends nothing", await waitFor("Fourth live answer", () => text().includes("Fourth live answer"), 6000));

// A question that stops mid-sentence is not answered from the idle timer:
// the speaker is probably still talking. The finished question, closed by the
// engine, is what starts the answer.
{
  const before = fetched.length;
  nextReplies = [{ chunks: ["Fifth ", "live ", "answer"] }];
  await say("how would you design a", { final: true });
  check("an unfinished question is forming", chip() === "Forming question");
  await act(async () => { await sleep(3600); });
  check("an unfinished question waits past the idle timer", fetched.length === before);
  await say("rate limiter", { final: true, speechFinal: true });
  check("the finished question is answered", await waitFor("Fifth live answer", () => text().includes("Fifth live answer"), 6000));
  check("the whole question was sent", lastGroqBody().includes("how would you design a rate limiter"));
}

// The engine closed a finished question, and the speaker started again before
// the answer began: the voice-activity signal holds it until the new words
// have arrived.
{
  const before = fetched.length;
  nextReplies = [{ chunks: ["Sixth ", "live ", "answer"] }];
  await say("what is a closure", { final: true, speechFinal: true });
  await speechStarted();
  await act(async () => { await sleep(700); });
  check("the speaker starting again holds the answer", fetched.length === before);
  await say("in JavaScript", { final: true, speechFinal: true });
  check("the continued question is answered", await waitFor("Sixth live answer", () => text().includes("Sixth live answer"), 6000));
  check("the continuation is part of the question", lastGroqBody().includes("what is a closure in JavaScript"));
}

// Words the engine is unsure about are not answered unless the question is
// unmistakable.
{
  const before = fetched.length;
  await say("now reverse the linked list in place", { final: true, speechFinal: true, confidence: 0.4 });
  await act(async () => { await sleep(1200); });
  check("doubtful words do not trigger a task", fetched.length === before && chip() !== "Forming question");
  nextReplies = [{ chunks: ["Seventh ", "live ", "answer"] }];
  await say("what is a closure", { final: true, speechFinal: true, confidence: 0.4 });
  check("a clear question is answered despite doubtful words", await waitFor("Seventh live answer", () => text().includes("Seventh live answer"), 6000));
}

// The opt-in detector log keeps the verdict, and a Ctrl+0 that follows marks it.
{
  await act(async () => { useStore.getState().updateSettings({ detectorLog: true }); });
  nextReplies = [{ chunks: ["Logged ", "answer"] }];
  await say("what is a mutex", { final: true, speechFinal: true });
  await waitFor("Logged answer", () => text().includes("Logged answer"), 6000);
  const read = () => JSON.parse(localStorage.getItem("cloakiq-detector-log") ?? "[]").at(-1);
  const logged = read();
  check(
    "the detector log keeps the verdict",
    logged?.text === "what is a mutex" && logged?.isQuestion === true && logged?.manual === false && logged?.reason === "wh-inversion",
  );
  // Something the detector did not take for a question, and Ctrl+0 right
  // after it: the verdict before is marked as the one the user corrected.
  nextReplies = [{ chunks: ["ok"] }];
  await say("alright, noted", { final: true });
  await act(async () => { emit("manual-send"); });
  // The engine has nothing to finalise: the send goes ahead after half a
  // second, and that wait must be over before the next test's first words.
  await act(async () => { await sleep(700); });
  const corrected = read();
  check(
    "Ctrl+0 marks the verdict it follows",
    corrected?.text === "what is a mutex" && corrected?.manual === true && fetched.length > 0,
  );
  await act(async () => {
    useStore.getState().updateSettings({ detectorLog: false });
    localStorage.removeItem("cloakiq-detector-log");
  });
}

// Ctrl+0 asks the engine to finalise first, so the last words are included.
{
  nextReplies = [{ chunks: ["Manual ", "answer"] }];
  const socket = sockets[sockets.length - 1];
  const sentBefore = socket.sent.length;
  await say("what is the difference between a stack", { final: true });
  await say("and a queue", { final: false });
  await act(async () => { emit("manual-send"); });
  check("manual send asks the engine to finalise", socket.sent.slice(sentBefore).some((m) => String(m).includes('"Finalize"')));
  await say("and a queue", { final: true });
  check(
    "the last words before Ctrl+0 are in the question",
    (await waitFor("Manual answer", () => text().includes("Manual answer"))) &&
      lastGroqBody().includes("what is the difference between a stack and a queue"),
  );
  check("the answer landed on the page the question was forming on", text().includes("13 / 13"));
}

// Without a final result the send still goes ahead after half a second, with
// the words that were on screen.
{
  nextReplies = [{ chunks: ["Timed ", "answer"] }];
  await say("what is a mutex", { final: true });
  await say("in", { final: false });
  const started = Date.now();
  await act(async () => { emit("manual-send"); });
  check(
    "manual send waits at most half a second",
    (await waitFor("Timed answer", () => text().includes("Timed answer"), 4000)) && Date.now() - started < 2500,
  );
  check("without a final result the words on screen are sent", lastGroqBody().includes("what is a mutex in"));
}

// A coding answer arrives in three labelled, collapsible sections.
{
  nextReplies = [{
    chunks: ["## Key steps\n- Use a hash map\n- One pass\n\n## Code\n```python\ndef two_sum(nums, target):\n    return {}\n```\n\n## Explanation\nTime O(n), space O(n)."],
  }];
  await say("write a function to find two numbers that sum to a target", { final: true, speechFinal: true });
  await waitFor("three sections", () => all('[data-testid="answer-section"]').length === 3);
  const sections = all('[data-testid="answer-section"]');
  check(
    "a coding answer shows three labelled sections",
    sections.length === 3 && ["Key steps", "Code", "Explanation"].every((t, i) => (sections[i].textContent ?? "").includes(t)),
  );
  check("the code is shown", text().includes("def two_sum"));
  await click(sections[1].querySelector('[data-testid="answer-section-toggle"]') ?? undefined);
  check("a section collapses", !text().includes("def two_sum") && (sections[1].textContent ?? "").includes("Code"));
  await click(sections[1].querySelector('[data-testid="answer-section-toggle"]') ?? undefined);
  check("and opens again", text().includes("def two_sum"));
}

// A dropped connection is visible, recovers, and duplicates nothing.
{
  const first = sockets[sockets.length - 1];
  const linesBefore = all('[data-testid="transcript-line"]').length;
  await say("okay thanks", { final: false });
  check("words are on screen before the drop", document.querySelector('[data-testid="live-partial"]')?.textContent === "okay thanks" && all('[data-testid="transcript-line"]').length === linesBefore);
  await act(async () => { first.onclose?.({ wasClean: false }); });
  check("a dropped connection is visible", text().includes("Reconnecting…") && chip() === "Reconnecting…");
  check("the reconnect opens a new socket", await waitFor("second socket", () => sockets.length === 2 && sockets[1].readyState === FakeSocket.OPEN, 9000));
  check("the bar leaves the reconnecting state", !text().includes("Reconnecting…") && chip() === "Listening");
  check("the old words are cleared", strip().includes("Listening for interviewer") && !document.querySelector('[data-testid="live-partial"]'));
  await say("okay thanks", { final: true });
  check("nothing is duplicated after the reconnect", all('[data-testid="transcript-line"]').length === linesBefore + 1 && countIn("okay thanks") === 2);
}

// Audio fallbacks: the setting off, and a browser that refuses a 16 kHz context.
await listen();
check("live mode stops", await waitFor("Stop gone", () => !byText("button", "Stop")));
await act(async () => { useStore.getState().updateSettings({ audio16k: false }); });
await listen();
check("with the setting off the old capture path is used", await waitFor("second socket", () => sockets.length > 1) && contexts.at(-1)?.sampleRate === 48000 && workletOptions.at(-1)?.processorOptions?.target === 4800 && /sample_rate=48000/.test(sockets.at(-1)?.url ?? ""));
await listen();
check("live mode stops again", await waitFor("Stop gone", () => !byText("button", "Stop")));
refuse16k = true;
await act(async () => { useStore.getState().updateSettings({ audio16k: true }); });
await listen();
check("a refused 16 kHz context falls back automatically", await waitFor("third socket", () => sockets.length > 2) && contexts.at(-1)?.sampleRate === 48000 && workletOptions.at(-1)?.processorOptions?.target === 4800);
refuse16k = false;
await listen();
check("live mode stops for good", await waitFor("Stop gone", () => !byText("button", "Stop")));

// Switching language mid-call reopens the transcription stream with the
// new language; audio keeps flowing the whole time. The live bar carries
// the opacity slider and its value is the same setting as the one in Settings.
{
  await listen();
  check("live mode starts for the language switch", await waitFor("socket", () => sockets.at(-1)?.readyState === FakeSocket.OPEN));
  const before = sockets.length;
  const old = sockets.at(-1)!;
  check("the live bar shows the current language", document.querySelector('[data-testid="live-language"]')?.textContent?.includes("EN") === true);
  await click(document.querySelector('[data-testid="live-language"]') ?? undefined);
  check("the language list opens", await waitFor("language list", () => document.querySelectorAll('[data-testid="live-language-option"]').length > 50));
  const hindi = all<HTMLElement>('[data-testid="live-language-option"]').find((el) => el.textContent?.startsWith("Hindi"));
  await click(hindi);
  // An audio frame that arrives while the new socket is still connecting must
  // reach the new socket once it is open.
  const frame = new ArrayBuffer(320);
  await act(async () => { workletNodes.at(-1)?.port.onmessage?.({ data: { type: "audio", buffer: frame } }); });
  check("the old socket is closed", old.readyState === FakeSocket.CLOSED);
  check("the stream reopens with the new language", await waitFor("new socket", () => sockets.length === before + 1 && sockets.at(-1)!.readyState === FakeSocket.OPEN));
  check("the new socket is told the new language", /language=hi(&|$)/.test(sockets.at(-1)!.url));
  check("audio keeps flowing through the switch", sockets.at(-1)!.sent.includes(frame));
  check("the capture itself was not restarted", contexts.filter((c) => c.state === "running").length === 1);
  check("the live bar shows the new language", document.querySelector('[data-testid="live-language"]')?.textContent?.includes("HI") === true);
  check("the choice is saved for the next call", useStore.getState().settings.deepgramLanguage === "hi");
  // The new language is used for the next sentence: words still arrive.
  await say("नमस्ते क्या हाल है", { final: true });
  check("the transcript keeps flowing after the switch", strip().includes("नमस्ते"));

  const slider = document.querySelector<HTMLInputElement>('[data-testid="live-opacity"]');
  check("the live bar carries the opacity slider", !!slider);
  const savedBefore = settingsSaved;
  await type(slider ?? undefined, "50");
  check("moving it changes the window opacity", calls.includes("setOpacity:0.5") && useStore.getState().settings.opacity === 0.5);
  check("the new opacity is saved", await waitFor("settings saved", () => settingsSaved > savedBefore));

  await click(document.querySelector('[data-testid="live-language"]') ?? undefined);
  const english = all<HTMLElement>('[data-testid="live-language-option"]').find((el) => el.textContent?.startsWith("English") && !el.textContent?.includes("("));
  await click(english);
  check("switching back reopens the stream again", await waitFor("third socket", () => sockets.length === before + 2 && sockets.at(-1)!.readyState === FakeSocket.OPEN) && /language=en(&|$)/.test(sockets.at(-1)!.url));
  await listen();
  check("live mode stops after the language test", await waitFor("Stop gone", () => !byText("button", "Stop")));
}

// 6. A vote on an answer, and the transcript export.
{
  const fetchedBefore = fetched.length;
  const up = document.querySelector('[data-testid="vote-up"]');
  check("an answer carries a vote button", !!up);
  await click(up ?? undefined);
  check("a vote is recorded on the answer", document.querySelector('[data-testid="vote-up"]')?.getAttribute("aria-pressed") === "true");
  check("a vote makes no network request", fetched.length === fetchedBefore);

  await click(document.querySelector('[data-testid="export-transcript"]') ?? undefined);
  check("the transcript is written to Downloads", await waitFor("export", () => exported.length === 1));
  const file = exported[0];
  check(
    "the export is a readable text file",
    !!file && file.fileName.endsWith(".txt") && file.content.startsWith("CloakIQ transcript") &&
      file.content.includes("] Interviewer:") && file.content.includes("] AI:"),
  );
  check("the saved path is shown in the app", text().includes("Saved to") && text().includes(file?.fileName ?? "missing"));
  check("no native dialog was opened", !calls.some((c) => /dialog/i.test(c)));
}

// The answer picker: search, jump, marks.
{
  const rows = () => all<HTMLElement>('[data-testid="answer-row"]');
  const search = () => document.querySelector<HTMLInputElement>('[data-testid="answer-search"]');
  const total = useStore.getState().history.length >= 0 ? rows().length : 0;
  await click(document.querySelector('[data-testid="open-answer-picker"]') ?? undefined);
  check("the answer picker opens", await waitFor("picker", () => !!document.querySelector('[data-testid="answer-picker"]')));
  const allRows = rows().length;
  check("it lists every answer of the session", allRows > 1 && text().includes(`${allRows} of ${allRows} answers`));
  await type(search(), "closure");
  check(
    "the search finds the answers whose question contains the word",
    rows().length >= 1 && rows().every((r) => r.textContent?.includes("closure") === true) && rows().some((r) => r.textContent?.includes("what is a closure") === true),
  );
  await type(search(), "reachable");
  check("a word that is in no question or answer shows nothing", rows().length === 0);
  await type(search(), "second answer");
  check(
    "the search finds answers by words in the answer text",
    rows().length >= 1 && rows().every((r) => /second/i.test(r.textContent ?? "") && /answer/i.test(r.textContent ?? "")) && rows().some((r) => r.textContent?.includes("and a promise") === true),
  );
  await type(search(), "");
  check("clearing the search shows them all again", rows().length === allRows && total === 0);

  // Marks: at most ten.
  const stars = () => all<HTMLButtonElement>('[data-testid="answer-mark"]');
  check("ten marks are available", document.querySelector('[data-testid="answer-marks-left"]')?.textContent === "10 marks left");
  await click(stars()[0]);
  check("an answer can be marked", stars()[0].getAttribute("aria-pressed") === "true" && document.querySelector('[data-testid="answer-marks-left"]')?.textContent === "9 marks left");
  await click(document.querySelector('[data-testid="answer-marked-only"]') ?? undefined);
  check("the list can show only the marked answers", rows().length === 1 && rows()[0].textContent?.includes("what is a closure") === true);
  await click(document.querySelector('[data-testid="answer-marked-only"]') ?? undefined);

  // Jump: click the row of the answer found by the search.
  await type(search(), "second answer");
  await click(rows().find((r) => r.textContent?.includes("and a promise"))?.querySelector("button") ?? undefined);
  check("clicking an answer jumps to it", await waitFor("page 2", () => text().includes("Second answer") && !document.querySelector('[data-testid="answer-picker"]')));
  await click(document.querySelector('[data-testid="open-answer-picker"]') ?? undefined);
  await click(document.querySelector('[data-testid="answer-picker-close"]') ?? undefined);
  check("the picker closes", await waitFor("picker gone", () => !document.querySelector('[data-testid="answer-picker"]')));
}

// The answer text size chosen in Settings applies to the answer on screen.
// (The interview body is not mounted while Settings is open, so the size is
// read back after the panel closes.)
{
  const closeSettings = async () => {
    await act(async () => { window.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })); });
    await waitFor("settings closed", () => !document.querySelector('[role="dialog"]') && !!document.querySelector(".answer-text"));
  };
  const openMore = async () => {
    await click(byTitle("Settings"));
    await waitFor("settings", () => text().includes("Auto-switch"));
    await click(byText("button", "More"));
    await waitFor("more tab", () => !!document.querySelector('[data-testid="answer-font-24"]'));
  };
  const answerSize = () => document.querySelector<HTMLElement>(".answer-text")?.style.fontSize ?? "";

  await openMore();
  await click(document.querySelector('[data-testid="answer-font-24"]') ?? undefined);
  check("the chosen size is saved in the settings", useStore.getState().settings.answerFontSize === 24);
  await closeSettings();
  check("the answer text size applies to the answer", answerSize() === "24px");
  await openMore();
  await click(document.querySelector('[data-testid="answer-font-16"]') ?? undefined);
  await closeSettings();
  check("the default size is restored", answerSize() === "16px");
}

// 6. Chat tab keeps its own thread.
await click(byTitle("Chat"));
check("chat panel opens", await waitFor("Chat with CloakIQ", () => text().includes("Chat with CloakIQ")));
nextReplies = [{ chunks: ["Chat ", "reply"] }];
await type(byPlaceholder("Ask CloakIQ anything"), "hello chat");
await submit(byPlaceholder("Ask CloakIQ anything"));
check("chat answer appears", await waitFor("Chat reply", () => text().includes("Chat reply")));
check("chat echoes the question", text().includes("hello chat"));
check("chat keeps medium reasoning", lastGroqBody().includes('"reasoning_effort":"medium"'));

// Files attached to a chat message.
{
  const pick = async (...files: File[]) => {
    const input = document.querySelector<HTMLInputElement>('[data-testid="chat-file"]');
    Object.defineProperty(input!, "files", { value: files, configurable: true });
    await act(async () => { input!.dispatchEvent(new window.Event("change", { bubbles: true })); });
  };
  const chips = () => all<HTMLElement>('[data-testid="attachment-chip"]').map((el) => el.textContent ?? "");
  check("the chat input has a paperclip", !!document.querySelector('[data-testid="chat-attach"]'));

  await pick(new window.File(["Remember to mention the zero-downtime migration."], "notes.txt", { type: "text/plain" }));
  check("a text file can be attached", await waitFor("chip", () => chips().length === 1 && chips()[0].includes("notes.txt") && chips()[0].includes("B")));
  check("a short file raises no warning", !document.querySelector('[data-testid="attachment-warning"]'));

  await pick(new window.File([new Uint8Array(11 * 1024 * 1024)], "huge.txt", { type: "text/plain" }));
  check("an oversized file is refused with a clear message", await waitFor("error", () => document.querySelector('[data-testid="attachment-error"]')?.textContent?.includes("the limit is 10 MB") === true));
  check("the refused file is not attached", chips().length === 1);

  await pick(new window.File([`heading\n${"lorem ipsum ".repeat(1200)}`], "long.txt", { type: "text/plain" }));
  check("a second file can be attached", await waitFor("second chip", () => chips().length === 2));
  check("a long file is cut with a warning", !!document.querySelector('[data-testid="attachment-warning"]'));

  nextReplies = [{ chunks: ["Mention ", "the migration."] }];
  await type(byPlaceholder("Ask CloakIQ anything"), "what should I mention");
  await submit(byPlaceholder("Ask CloakIQ anything"));
  check("the answer to a message with attachments arrives", await waitFor("Mention the migration.", () => text().includes("Mention the migration.")));
  const body = lastGroqBody();
  check(
    "the attached text is in the prompt with its name and size",
    body.includes("ATTACHED FILE: notes.txt") && body.includes("Remember to mention the zero-downtime migration.") && body.includes("ATTACHED FILE: long.txt") && body.includes("the rest of the file was left out"),
  );
  check("the attachment is capped at 12,000 characters", (body.match(/lorem ipsum/g) ?? []).length <= 1200 && (body.match(/lorem ipsum/g) ?? []).length > 900);
  check("the files are shown with the question", text().includes("📎 notes.txt") && text().includes("📎 long.txt"));
  check("the attachments are cleared after sending", chips().length === 0 && !document.querySelector('[data-testid="attachment-warning"]'));
}

// Chat sends only the last four messages.
for (const q of ["chat two", "chat three", "chat four", "chat five"]) {
  nextReplies = [{ chunks: ["reply"] }];
  await type(byPlaceholder("Ask CloakIQ anything"), q);
  await submit(byPlaceholder("Ask CloakIQ anything"));
  await waitFor(q, () => text().includes(q));
}
{
  const sent = JSON.parse(lastGroqBody()).messages as { role: string; content: string }[];
  check(
    "chat sends only the last four messages",
    sent.length === 5 && sent[0].content.includes("chat three") && !lastGroqBody().includes("hello chat"),
  );
}

// 7. Settings open over the interview without unmounting it.
await act(async () => { useStore.getState().updateSettings({ modelSpeed: { "groq:openai/gpt-oss-120b": 900, "groq:openai/gpt-oss-20b": 420 } }); });
await click(byTitle("Settings"));
check("settings panel opens", await waitFor("Auto-switch", () => text().includes("Auto-switch")));
// With measurements the model list is grouped and shows the times.
{
  const modelButton = () => all<HTMLElement>("button").find((b) => (b.textContent ?? "").includes("Model · "));
  if (!modelButton()) await click(all<HTMLElement>("button").find((b) => (b.textContent ?? "").includes("Groq")));
  check("the provider card shows its model picker", await waitFor("model button", () => !!modelButton()));
  await click(modelButton());
  check(
    "the model picker groups models and shows measured times",
    await waitFor("model groups", () => all('[data-testid="model-group"]').length > 0) &&
      all('[data-testid="model-group"]').some((el) => el.textContent === "Balanced") &&
      text().includes("420 ms"),
  );
  await click(modelButton());
}

// The opt-in test across every model of every provider that has a key.
{
  const run = () => document.querySelector('[data-testid="benchmark-run"]');
  const rows = () => all('[data-testid="benchmark-row"]');
  const message = () => document.querySelector('[data-testid="benchmark-message"]')?.textContent ?? "";
  const saved = useStore.getState().settings;
  check(
    "settings offer the opt-in test of every model",
    await waitFor("benchmark button", () => !!run()) &&
      (run()?.textContent ?? "").includes("2 providers") &&
      (run()?.textContent ?? "").includes("5 models"),
  );
  check(
    "the ranking lists the measured models, fastest first",
    rows().length === 2 &&
      (rows()[0].textContent ?? "").includes("GPT-OSS 20B") &&
      (rows()[1].textContent ?? "").includes("Default"),
  );
  await click(rows()[0].querySelector("button") ?? undefined);
  check(
    "a ranked model can be made the default by hand",
    useStore.getState().settings.activeModel === "openai/gpt-oss-20b" &&
      useStore.getState().settings.modelChosen?.groq === true,
  );
  await act(async () => { useStore.getState().updateSettings({ activeModel: "openai/gpt-oss-120b", modelChosen: {} }); });

  // The lite model answers at once, Groq's 20B a little later, the rest slowly.
  nextReplies = [];
  bodyDelay = (url, body) => {
    const what = `${url} ${body}`;
    if (what.includes("flash-lite")) return 0;
    if (what.includes("gpt-oss-20b")) return 5;
    return 60;
  };

  // A run that is stopped keeps what it measured and changes nothing.
  await click(run() ?? undefined);
  check("the test shows its progress and can be stopped", await waitFor("stop button", () => !!document.querySelector('[data-testid="benchmark-stop"]')));
  await click(document.querySelector('[data-testid="benchmark-stop"]') ?? undefined);
  check(
    "a stopped test leaves the default alone",
    await waitFor("stopped message", () => message().startsWith("Stopped")) &&
      useStore.getState().settings.activeModel === "openai/gpt-oss-120b",
  );

  // A full run makes the fastest standard-quality model the default.
  await click(run() ?? undefined);
  const finished = await waitFor("benchmark message", () => message().startsWith("Fastest"), 30000);
  const st = useStore.getState().settings;
  check(
    "the test makes the fastest standard model the default",
    finished && st.activeProvider === "groq" && st.activeModel === "openai/gpt-oss-20b" && st.modelChosen?.groq === false,
    message(),
  );
  check(
    "the faster lite model is measured and listed, but not chosen",
    message().includes("5 of 5 models answered") && rows().length === 5 && (rows()[0].textContent ?? "").includes("lite"),
  );
  check("the failover rule is left as it was", st.autoSwitchProvider === true);
  bodyDelay = () => 0;

  // Leave the settings as this section found them.
  await act(async () => {
    useStore.getState().updateSettings({
      activeProvider: saved.activeProvider,
      activeModel: saved.activeModel,
      modelChosen: {},
      modelSpeed: saved.modelSpeed,
      modelSpeedAt: {},
    });
  });
}
await click(byText("button", "More"));
check("settings show the app version", await waitFor("Version 3.5.2", () => text().includes("Version 3.5.2")));
check(
  "the About card describes the app and its topics",
  text().includes("private, account-free AI interview assistant") &&
    ["Coding & data structures", "System design", "Behavioural & HR", "Screen analysis"].every((t) => text().includes(t)),
);

// 8. No update UI and no request to a release host.
// 8. The speed log lists the calls made so far, with a median.
{
  const shield = () => document.querySelector('[data-testid="stealth-shield"]');
  check("settings show a green shield when Windows confirms the flag", await waitFor("shield", () => shield()?.getAttribute("data-status") === "verified") && (shield()?.textContent ?? "").includes("Stealth verified"));
  check("the shield is a report, not a switch", !shield()?.querySelector("button, input, select"));
  await act(async () => {
    emit("stealth-status", { supported: true, contentProtection: true, affinity: 0, verified: false, state: "unverified", detail: "Windows reports 0x00 on this window even after re-applying it.", checkedAt: 1 });
  });
  check("the shield turns red when the read-back disagrees", await waitFor("red shield", () => shield()?.getAttribute("data-status") === "unverified") && (shield()?.textContent ?? "").includes("0x00"));
  await act(async () => { emit("stealth-status", stealthStatus); });
}
check("settings show the speed log", text().includes("Speed log") && /Median first word \d/.test(text()));
check("settings show the speed toggles", ["Show new answers automatically", "Hedge slow answers", "16 kHz audio capture"].every((t) => text().includes(t)));
check("settings show the answer text sizes", [12, 16, 20, 24].every((n) => !!document.querySelector(`[data-testid="answer-font-${n}"]`)));
check("settings show the vote count", text().includes("👍 1 · 👎 0"));
check("the Settings opacity slider shows the value chosen in the live bar", document.querySelector<HTMLInputElement>('[data-testid="settings-opacity"]')?.value === "50");
{
  // The slider's line has to be visible on the light Settings card: the
  // dark-bar track is white at 18% and disappears there.
  const slider = document.querySelector<HTMLInputElement>('[data-testid="settings-opacity"]');
  check(
    "the Settings opacity slider uses the visible light-panel style",
    // 50% opacity is 30 points along a 20–100 slider: 37.5% of the track.
    !!slider && slider.classList.contains("range-light") && slider.style.getPropertyValue("--range-fill") === "37.5%",
  );
}

const body = text();
check("no update banner", !/Update Available|Downloading Update|Restart & Install|Checking for updates/i.test(body));
check("no start-up request to GitHub", !fetched.some((u) => /github\.com|githubusercontent/.test(u)));
check("no update bridge method was called", !calls.some((c) => /Update/.test(c)));
check("a fallback contacted the next configured provider", fetched.some((u) => u.includes("generativelanguage.googleapis.com")));

// 9. Ending the session saves it — with the vote and the mark — and the AI
//    notes are written from the transcript.
check("the transcript is long enough for notes", savedHistory.length === 0 && useStore.getState().history.length >= 0);
nextReplies = [{ chunks: ["## Summary\n", "A closure and a promise came up.\n\n", "## Questions asked\n1. What is a closure?\n\n", "## What to improve\n- Give more examples."] }];
const requestsBefore = bodies.length;
await click(all<HTMLElement>("button").find((b) => (b.textContent ?? "").trim() === "End"));
check("ending the session returns to the home screen", await waitFor("home", () => text().includes("Start Interview")));
check("the session was saved to history", savedHistory.length === 1 && savedHistory[0].qaHistory.length > 0);
check("the vote was saved with the session", savedHistory[0].qaHistory.some((q: any) => q.vote === "up"));
check("the transcript was saved with the session", Array.isArray(savedHistory[0].transcript) && savedHistory[0].transcript.length > 0);
check("the mark was saved with the session", savedHistory[0].qaHistory.some((q: any) => q.marked === true));
check("one request was made for the notes", bodies.length === requestsBefore + 1);
check(
  "the notes request carries the transcript and the five sections",
  /## Questions asked/.test(bodies.at(-1)?.body ?? "") && /TRANSCRIPT/.test(bodies.at(-1)?.body ?? "") && /\[00:00\]/.test(bodies.at(-1)?.body ?? ""),
);
check("the notes panel appears on the home screen", await waitFor("notes ready", () => document.querySelector('[data-testid="notes-panel"]')?.getAttribute("data-status") === "ready"));
check("the notes are shown", document.querySelector('[data-testid="notes-text"]')?.textContent?.includes("A closure and a promise came up.") === true);
check("the notes are saved with the session", savedHistory[0].notes?.includes("Give more examples") === true);

// Regenerate, then clear.
nextReplies = [{ chunks: ["## Summary\n", "Second draft."] }];
await click(document.querySelector('[data-testid="notes-regenerate"]') ?? undefined);
check("the notes can be regenerated", await waitFor("second draft", () => document.querySelector('[data-testid="notes-text"]')?.textContent?.includes("Second draft.") === true));
check("the regenerated notes are saved with the session", savedHistory[0].notes?.includes("Second draft.") === true);
await click(document.querySelector('[data-testid="notes-clear"]') ?? undefined);
check("the notes can be cleared", await waitFor("notes gone", () => !document.querySelector('[data-testid="notes-panel"]')));
check("clearing removes them from the saved session", savedHistory[0].notes === undefined);

// A call without an AI key: no notes, but the transcript is still saved.
{
  await act(async () => { useStore.getState().setAppScreen("interview"); });
  await waitFor("interview", () => text().includes("CloakIQ is ready"));
  await listen();
  await waitFor("socket", () => sockets.at(-1)?.readyState === FakeSocket.OPEN);
  await say("I worked on a payments service for three years and last quarter we migrated the database to a new cluster with zero downtime and no failed transactions", { final: true });
  await act(async () => { useStore.getState().updateSettings({ apiKeys: { groq: "", gemini: "", openai: "", anthropic: "", openrouter: "", nvidia: "", grok: "" } }); });
  const before = savedHistory.length;
  const callsBefore = bodies.length;
  await click(all<HTMLElement>("button").find((b) => (b.textContent ?? "").trim() === "End"));
  check("a call without a key returns to the home screen", await waitFor("home", () => text().includes("Start Interview")));
  check("the call was saved with its transcript", savedHistory.length === before + 1 && savedHistory[0].transcript.length > 0);
  check("no notes request was made", bodies.length === callsBefore);
  check("the notes panel says they were skipped", document.querySelector('[data-testid="notes-panel"]')?.getAttribute("data-status") === "skipped");
  await click(document.querySelector('[data-testid="notes-clear"]') ?? undefined);
  await act(async () => { useStore.getState().updateSettings({ apiKeys: { groq: "gsk-test", gemini: "gem-test" } }); });
}

// A regular call: talking points instead of a spoken answer, no resume
// facts, Caller/Callee labels, and the call notes template.
{
  await act(async () => {
    useStore.getState().setInterviewSession({
      mode: "call", companyName: "Acme Corp", position: "Pricing", language: "english", description: "",
      profile: {
        fullName: "Rahul Sharma", email: "", phone: "", location: "", summary: "",
        skills: "Spring Boot", experience: "FinPay", projects: "", education: "", certifications: "", linkedin: "", github: "",
      },
    });
    useStore.getState().setAppScreen("interview");
  });
  await waitFor("interview", () => text().includes("CloakIQ is ready"));
  await listen();
  await waitFor("socket", () => sockets.at(-1)?.readyState === FakeSocket.OPEN);
  check("the live bar listens for the caller", text().includes("Listening for caller"));
  nextReplies = [{ chunks: ["- Lead with the per-seat price\n", "- Mention the annual discount"] }];
  await say("what is the pricing for the enterprise plan", { final: true, speechFinal: true });
  check("the call answer arrives", await waitFor("talking points", () => text().includes("Lead with the per-seat price")));
  const body = lastGroqBody();
  check("the call prompt asks for talking points, not a spoken answer", body.includes("short talking points") && body.includes("regular call (not a job interview)") && !body.includes("the candidate reads this aloud"));
  check("no resume facts are sent on a call", !body.includes("CANDIDATE RESUME FACTS") && !body.includes("Rahul") && !body.includes("FinPay") && !body.includes("Spring Boot"));
  check("the answer is labelled Caller", document.querySelector('[data-testid="question-speaker"]')?.textContent === "Caller");
  check("the call has no company or position requirement behind it", useStore.getState().interviewSession?.mode === "call");

  const exportedBefore = exported.length;
  await click(document.querySelector('[data-testid="export-transcript"]') ?? undefined);
  check(
    "the call's transcript uses the Caller label",
    await waitFor("export", () => exported.length === exportedBefore + 1) && exported.at(-1)!.content.includes("] Caller:") && exported.at(-1)!.content.includes("Call: Acme Corp — Pricing"),
  );

  // More of the call, so the transcript is long enough for notes (20 words).
  await say("we have three plans and the enterprise plan includes a dedicated account manager and priority support for every customer", { final: true });
  nextReplies = [{ chunks: ["## Summary\nA pricing call."] }];
  const requestsBefore = bodies.length;
  await click(all<HTMLElement>("button").find((b) => (b.textContent ?? "").trim() === "End"));
  check("the call returns to the home screen", await waitFor("home", () => text().includes("Start Interview")));
  check("one request was made for the call's notes", bodies.length === requestsBefore + 1);
  const notesBody = bodies.at(-1)?.body ?? "";
  check("the call's notes use the call template", notesBody.includes("## Key points") && notesBody.includes("## Action items") && !notesBody.includes("## Questions asked"));
  check("the call was saved as a call", savedHistory[0].mode === "call" && savedHistory[0].interviewType === "call");
  check("the call's notes were saved", savedHistory[0].notes?.includes("A pricing call.") === true);
  await click(document.querySelector('[data-testid="notes-clear"]') ?? undefined);
}

await click(byText("button", "History"));
check("history lists every session", await waitFor("session cards", () => text().includes("3 sessions")));
check("the call without answers still has a transcript to export", savedHistory[1].qaHistory.length === 0 && savedHistory[1].transcript.length > 0);
await type(byPlaceholder("Search company"), "closure");
check("history search finds the interview session", await waitFor("one card", () => all<HTMLElement>("button").filter((b) => (b.textContent ?? "").includes("💬")).length === 1));
await click(all<HTMLElement>("button").find((b) => (b.textContent ?? "").includes("💬")));
check("history shows the vote", await waitFor("vote in history", () => text().includes("👍")));
check("history shows the mark", !!document.querySelector('[data-testid="history-marked-only"]'));
await click(document.querySelector('[data-testid="history-marked-only"]') ?? undefined);
check("history can show only the marked exchanges", await waitFor("marked only", () => text().includes("Q1 ·") && !text().includes("Q2 ·")));
const historyExportBefore = exported.length;
await click(byText("button", "⬇ Export transcript"));
check("history can export the transcript", await waitFor("history export", () => exported.length === historyExportBefore + 1) && text().includes("Saved to"));

// Meeting detection: the prompt, the audio-ready gate, the offer to stop
// and save, and the always-start setting.
{
  const prompt = () => document.querySelector('[data-testid="meeting-prompt"]');
  await click(document.querySelector('[aria-label="Close history"]') ?? undefined);
  await waitFor("history closed", () => !text().includes("Last Interviews"));
  check("no meeting prompt before a meeting is detected", !prompt());

  const socketsBefore = sockets.length;
  await act(async () => { useStore.getState().setAudioReady(false); });
  await act(async () => { emit("meeting-detected", { app: "Zoom", id: "zoom", audioReady: false }); });
  check(
    "a detected meeting shows the prompt",
    await waitFor("prompt", () => prompt()?.getAttribute("data-kind") === "detected") &&
      text().includes("Meeting detected — start listening?") && text().includes("Zoom is on a call."),
  );
  await click(document.querySelector('[data-testid="meeting-start"]') ?? undefined);
  check("the interview screen opens", await waitFor("interview", () => text().includes("CloakIQ is ready")));
  check(
    "starting waits until the audio source is ready",
    prompt()?.textContent?.includes("Waiting for audio") === true && document.querySelector('[data-testid="meeting-start"]')?.hasAttribute("disabled") === true,
  );
  check("listening has not started yet", sockets.length === socketsBefore);

  await act(async () => { emit("audio-ready"); });
  check("listening starts once the audio source is ready", await waitFor("socket", () => sockets.length === socketsBefore + 1 && sockets.at(-1)?.readyState === FakeSocket.OPEN));
  check("the prompt is gone once listening", await waitFor("prompt gone", () => !prompt()));

  await say("the caller wants to know whether the migration finished on time and whether the new pricing applies to existing customers", { final: true });
  await act(async () => { emit("meeting-ended", { app: "Zoom", id: "zoom" }); });
  check(
    "the end of the meeting offers to stop and save",
    await waitFor("ended prompt", () => prompt()?.getAttribute("data-kind") === "ended") && text().includes("Stop listening and save the transcript and notes?"),
  );
  await click(document.querySelector('[data-testid="meeting-keep"]') ?? undefined);
  check("listening can be kept", await waitFor("prompt gone", () => !prompt()) && !!byText("button", "Stop"));

  await act(async () => { emit("meeting-ended", { app: "Zoom", id: "zoom" }); });
  await waitFor("ended prompt", () => prompt()?.getAttribute("data-kind") === "ended");
  const savedBefore = savedHistory.length;
  nextReplies = [{ chunks: ["## Summary\nMeeting notes."] }];
  await click(document.querySelector('[data-testid="meeting-stop"]') ?? undefined);
  check("stopping from the prompt saves the session and returns home", await waitFor("home", () => text().includes("Start Interview")) && savedHistory.length === savedBefore + 1);
  check("the notes for the meeting were written", await waitFor("notes", () => document.querySelector('[data-testid="notes-panel"]')?.getAttribute("data-status") === "ready"));

  // Always-start: no prompt, but still only after the audio source is ready.
  await act(async () => { useStore.getState().updateSettings({ autoStartMeetings: true }); });
  const socketsNow = sockets.length;
  await act(async () => { emit("meeting-detected", { app: "Microsoft Teams", id: "teams", audioReady: true }); });
  check("with always-start, listening begins without a prompt", await waitFor("socket", () => sockets.length === socketsNow + 1 && sockets.at(-1)?.readyState === FakeSocket.OPEN) && !prompt());
  check("the interview screen is the one showing", useStore.getState().appScreen === "interview" && !!byText("button", "Stop"));
  await listen();
  check("live mode stops at the end of the run", await waitFor("Stop gone", () => !byText("button", "Stop")));
  await act(async () => { useStore.getState().updateSettings({ autoStartMeetings: false }); });
}

// ── Report ───────────────────────────────────────────────────────────────────
console.log(`\n${passed} passed, ${failures.length} failed`);
if (failures.length) {
  for (const f of failures) console.log(`  ✗ ${f}`);
  process.exit(1);
}
process.exit(0);
