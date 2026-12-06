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
class NoopObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
  takeRecords() { return []; }
}
g.ResizeObserver = window.ResizeObserver = NoopObserver as any;
g.IntersectionObserver = window.IntersectionObserver = NoopObserver as any;
(window as any).URL.createObjectURL = () => "blob:stub";
(window as any).URL.revokeObjectURL = () => {};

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
  enableMouse: () => { calls.push("enableMouse"); },
  disableMouse: () => { calls.push("disableMouse"); },
  hide: () => {}, show: () => {}, quit: () => {},
  getVersion: () => "3.5.2",
  onShow: on("show"),
  captureFullscreen: () => Promise.resolve("data:image/png;base64,iVBORw0KGgo="),
  getSettings: () => Promise.resolve(savedSettings),
  saveSettings: () => Promise.resolve(),
  setOpacity: (v: number) => { calls.push(`setOpacity:${v}`); },
  setSize: () => {},
  getHistory: () => Promise.resolve([]),
  saveHistory: () => Promise.resolve(),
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

// ── Network stub ─────────────────────────────────────────────────────────────
const fetched: string[] = [];
type Reply = { status?: number; chunks?: string[]; body?: string; delayMs?: number };
let nextReplies: Reply[] = [];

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
  if (init?.method === "HEAD") return new Response("", { status: 200 });
  if (url.includes("api.groq.com")) {
    const reply = nextReplies.shift() ?? { chunks: ["ok"] };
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

// 2. Entering the interview shows the ready state.
await act(async () => { useStore.getState().setAppScreen("interview"); });
check("interview screen shows the ready state", await waitFor("CloakIQ is ready", () => text().includes("CloakIQ is ready")));
check("pager is empty before any answer", text().includes("—"));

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
await type(byPlaceholder("Ask AI anything"), "what happens when groq fails");
await submit(byPlaceholder("Ask AI anything"));
check("a 500 on the chosen provider falls back to the next one", await waitFor("Gemini saved the answer", () => text().includes("Gemini saved the answer")));
check("the switch notice says which provider failed and why", /Groq error 500 — this answer used gemini instead/.test(text()));
check("the failed provider's own error is not shown as a failure", !text().includes("server on fire"));

// 6. Chat tab keeps its own thread.
await click(byTitle("Chat"));
check("chat panel opens", await waitFor("Chat with CloakIQ", () => text().includes("Chat with CloakIQ")));
nextReplies = [{ chunks: ["Chat ", "reply"] }];
await type(byPlaceholder("Ask CloakIQ anything"), "hello chat");
await submit(byPlaceholder("Ask CloakIQ anything"));
check("chat answer appears", await waitFor("Chat reply", () => text().includes("Chat reply")));
check("chat echoes the question", text().includes("hello chat"));

// 7. Settings open over the interview without unmounting it.
await click(byTitle("Settings"));
check("settings panel opens", await waitFor("Auto-switch", () => text().includes("Auto-switch")));
await click(byText("button", "More"));
check("settings show the app version", await waitFor("Version 3.5.2", () => text().includes("Version 3.5.2")));

// 8. No update UI and no request to a release host.
const body = text();
check("no update banner", !/Update Available|Downloading Update|Restart & Install|Checking for updates/i.test(body));
check("no start-up request to GitHub", !fetched.some((u) => /github\.com|githubusercontent/.test(u)));
check("no update bridge method was called", !calls.some((c) => /Update/.test(c)));
check("a fallback contacted the next configured provider", fetched.some((u) => u.includes("generativelanguage.googleapis.com")));

// ── Report ───────────────────────────────────────────────────────────────────
console.log(`\n${passed} passed, ${failures.length} failed`);
if (failures.length) {
  for (const f of failures) console.log(`  ✗ ${f}`);
  process.exit(1);
}
process.exit(0);
