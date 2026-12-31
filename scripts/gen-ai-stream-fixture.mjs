#!/usr/bin/env node
// Writes the fixture the Rust AI provider clients are checked against.
//
// The TypeScript in src/lib/ai/ is the reference. For every scenario this
// script lets the real streamWithFallback run against a fetch and an Electron
// proxy that are replaced by stubs, and writes down what was sent, what came
// back and what the caller saw:
// rust/crates/cloakiq-core/tests/fixtures/ai-stream-parity.jsonl, one JSON
// object per line:
//
//   {"k":"stream","name":"gemini answers","primary":"gemini","prompt":"Q",...,
//    "responses":[{"status":200,"body":"data: {...}\n\n","cuts":[5,9]}],
//    "requests":[{"via":"fetch","method":"POST","url":"https://...","headers":{...},"body":"{...}"}],
//    "attempts":[{"provider":"gemini","model":"gemini-3.6-flash","attempt":0}],
//    "fallbacks":[{"from":"groq","to":"gemini","reason":"quota","message":"...","status":429}],
//    "chunks":["Hel","lo"],"error":null}
//
// A response is the status, the body and the byte offsets the body is cut at
// before it is handed over (so a line, or a character, can arrive in two
// pieces). "throw" makes the request fail with that error instead;
// "failAfter" makes the body fail after that many pieces. The two providers
// that go through the Electron proxy are recorded as "via":"nvidia" and
// "via":"anthropic" with the key and the body the proxy is given.
//
// Run it again after changing the TypeScript, then run the Rust tests:
// `node scripts/gen-ai-stream-fixture.mjs && (cd rust && cargo test)`.
//
//   node scripts/gen-ai-stream-fixture.mjs            write the fixture
//   node scripts/gen-ai-stream-fixture.mjs --check    fail if it is out of date
import { build } from "esbuild";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const outFile = join(root, "rust/crates/cloakiq-core/tests/fixtures/ai-stream-parity.jsonl");
const check = process.argv.includes("--check");

// --- The reference modules, bundled so Node can import them. ---------------
const outDir = mkdtempSync(join(tmpdir(), "cloakiq-ai-stream-"));
await build({
  stdin: {
    contents: [
      'export { streamWithFallback, candidateOrder } from "./src/lib/ai/index";',
      'export { apiErrorStatus, isAbortError } from "./src/lib/ai/types";',
      'export { clearUnhealthy, markUnhealthy, failureFingerprint } from "./src/lib/ai/health";',
    ].join("\n"),
    resolveDir: root,
    sourcefile: "ai-stream-fixture-entry.ts",
    loader: "ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile: join(outDir, "ai.mjs"),
  outExtension: { ".js": ".mjs" },
  logLevel: "silent",
});
const ai = await import(pathToFileURL(join(outDir, "ai.mjs")).href);
rmSync(outDir, { recursive: true, force: true });

const {
  streamWithFallback,
  candidateOrder,
  apiErrorStatus,
  isAbortError,
  clearUnhealthy,
  markUnhealthy,
  failureFingerprint,
} = ai;

// The providers log every call; the fixture is what this script prints.
const realConsole = { log: console.log, error: console.error, warn: console.warn };
const quiet = { log() {}, error() {}, warn() {} };

// 3 December 2026, 10:30 UTC - the instant the other fixtures use.
const NOW = Date.UTC(2026, 11, 3, 10, 30, 0);
Date.now = () => NOW;

// --- The stubs ---------------------------------------------------------------
let queue = [];
let requests = [];

function makeError(spec) {
  const error = new Error(spec.message ?? "");
  if (spec.name) error.name = spec.name;
  return error;
}

function pieces(spec) {
  const bytes = new TextEncoder().encode(spec.body ?? "");
  const cuts = spec.cuts ?? [bytes.length];
  const out = [];
  let at = 0;
  for (const cut of cuts) {
    if (cut > at && cut < bytes.length) {
      out.push(bytes.slice(at, cut));
      at = cut;
    }
  }
  if (at < bytes.length || out.length === 0) out.push(bytes.slice(at));
  return out;
}

function fakeResponse(spec) {
  const text = spec.body ?? "";
  const parts = pieces(spec);
  return {
    ok: spec.status >= 200 && spec.status < 300,
    status: spec.status,
    statusText: spec.statusText ?? "",
    async json() {
      return JSON.parse(text);
    },
    async text() {
      return text;
    },
    clone() {
      return fakeResponse(spec);
    },
    body: {
      getReader() {
        let index = 0;
        return {
          async read() {
            if (spec.failAfter !== undefined && index >= spec.failAfter) throw makeError(spec.throw);
            if (index >= parts.length) return { done: true, value: undefined };
            const value = parts[index];
            index += 1;
            return { done: false, value };
          },
        };
      },
    },
  };
}

// The models listings a 404/410 answer asks for (gemini.ts/nvidia.ts try
// another model from the key's own listing). Answered out of band here and
// in the Rust replay, byte-identical on both sides.
const NVIDIA_LISTING = JSON.stringify({ object: "list", data: [{ id: "google/gemma-4-31b-it" }, { id: "z-ai/glm-5.3-flash" }, { id: "nvidia/nemotron-3.5-lightning-30b-a3b" }, { id: "nvidia/nv-embed-v1" }] });
const GEMINI_LISTING = JSON.stringify({ models: [{ name: "models/gemini-3.6-flash" }, { name: "models/gemini-3.8-flash" }, { name: "models/embedding-001" }, { name: "models/gemini-3.1-flash-lite" }] });
const GEMINI_MODELS_URL = "https://generativelanguage.googleapis.com/v1beta/models";

globalThis.fetch = async (url, init) => {
  requests.push({
    via: "fetch",
    method: init.method,
    url,
    headers: init.headers,
    body: init.body,
  });
  if (url === GEMINI_MODELS_URL) return fakeResponse({ status: 200, body: GEMINI_LISTING });
  const spec = queue.shift();
  if (!spec) throw new Error(`the fixture has no response left for ${url}`);
  // With "failAfter" the request succeeds and the body fails later.
  if (spec.throw && spec.failAfter === undefined) throw makeError(spec.throw);
  return fakeResponse(spec);
};

function proxy(name) {
  return async (apiKey, body) => {
    requests.push({ via: name, key: apiKey, body: JSON.stringify(body) });
    const spec = queue.shift();
    if (!spec) throw new Error(`the fixture has no response left for ${name}`);
    if (spec.throw) throw makeError(spec.throw);
    return { ok: spec.status >= 200 && spec.status < 300, status: spec.status, data: spec.body ?? "" };
  };
}
globalThis.window = {
  cloakiq: { nvidiaApiCall: proxy("nvidia"), anthropicApiCall: proxy("anthropic"), requestyApiCall: proxy("requesty"), cohereApiCall: proxy("cohere"), huggingfaceApiCall: proxy("huggingface"), nvidiaTestKey: async (apiKey) => { requests.push({ via: "nvidia-list", method: "GET", key: apiKey }); return { ok: true, status: 200, data: NVIDIA_LISTING }; } },
};

// --- Scenarios ---------------------------------------------------------------
const records = [];
const ALL = ["groq", "gemini", "openrouter", "nvidia", "requesty", "cohere", "huggingface", "openai", "anthropic", "grok"];
const keysOf = (names) => Object.fromEntries(names.map((name) => [name, `k-${name}`]));
const ALL_KEYS = keysOf(ALL);

const sse = (lines) => lines.map((line) => (typeof line === "string" ? line : `data: ${JSON.stringify(line)}\n\n`)).join("");
const openaiChunk = (content) => ({ choices: [{ delta: { content } }] });
const geminiChunk = (text) => ({ candidates: [{ content: { parts: [{ text }] } }] });
const ok = (body, extra = {}) => ({ status: 200, statusText: "OK", body, ...extra });
const fail = (status, body, statusText = "") => ({ status, statusText, body });

// The same answer for every provider: three pieces of text, a malformed line,
// an empty piece, a comment and an event line, cut in the middle of a line
// and in the middle of a character.
const STREAM_BODY = sse([
  openaiChunk("Hel"),
  openaiChunk("lo — "),
  "data: {not json}\n\n",
  ": keep-alive\n\n",
  "event: message\n",
  openaiChunk(""),
  openaiChunk("日本語 "),
  openaiChunk("🎯"),
  openaiChunk(null),
  "data: [DONE]\n\n",
]);
const GEMINI_BODY = sse([
  geminiChunk("Hel"),
  geminiChunk("lo — "),
  "data: {not json}\n\n",
  ": keep-alive\n\n",
  "event: message\n",
  geminiChunk(""),
  geminiChunk("日本語 "),
  geminiChunk("🎯"),
  "data: [DONE]\n\n",
]);
const OPENAI_TEXT = ["Hel", "lo — ", "日本語 ", "🎯"];

// Byte offsets that cut a body in the middle of a line and in the middle of
// a character, so the reader has to keep a partial line and a partial
// character between two pieces.
function oddCuts(body) {
  const bytes = new TextEncoder().encode(body);
  const cuts = new Set();
  for (let i = 1; i < bytes.length; i++) {
    if (bytes[i] >= 0xc0 && cuts.size < 6) cuts.add(i + 1);
    if (bytes[i] === 0x0a && i > 2) cuts.add(i - 2);
  }
  for (let i = 17; i < bytes.length; i += 37) cuts.add(i);
  return [...cuts].sort((a, b) => a - b);
}

// Offsets that end the first piece right after the first line and cut the
// second line in two: the first piece of text is shown, the second is not.
function afterFirstLine(body) {
  const first = body.indexOf("\n\n") + 2;
  return [first, first + 10];
}

async function run(sc) {
  clearUnhealthy();
  requests = [];
  const sick = [];
  for (const mark of sc.sick ?? []) {
    const at = NOW - mark.ago;
    markUnhealthy(mark.p, failureFingerprint(mark.key ?? ALL_KEYS[mark.p] ?? "", mark.model), at);
    sick.push({ p: mark.p, key: mark.key ?? ALL_KEYS[mark.p] ?? "", model: mark.model, at });
  }
  // The responses may be written for the order the providers are tried in.
  const order = candidateOrder(
    sc.primary,
    { model: sc.model, base64Image: sc.image ? "x" : undefined },
    sc.keys ?? {},
    sc.enabled ?? true,
    sc.speed,
    sc.at,
  );
  const responses = typeof sc.responses === "function" ? sc.responses(order) : sc.responses;
  queue = [...responses];
  const options = { prompt: sc.prompt ?? "Q", model: sc.model, apiKey: "" };
  if (sc.messages) options.messages = sc.messages;
  if (sc.maxTokens !== undefined) options.maxTokens = sc.maxTokens;
  if (sc.image !== undefined) options.base64Image = sc.image;
  if (sc.mimeType !== undefined) options.mimeType = sc.mimeType;
  if (sc.reasoningEffort !== undefined) options.reasoningEffort = sc.reasoningEffort;
  if (sc.cancel) options.userSignal = AbortSignal.abort();

  const attempts = [];
  const fallbacks = [];
  const chunks = [];
  let error = null;
  Object.assign(console, quiet);
  try {
    for await (const chunk of streamWithFallback(
      sc.primary,
      options,
      sc.keys ?? {},
      sc.enabled ?? true,
      (event) =>
        fallbacks.push({
          from: event.from,
          to: event.to,
          reason: event.reason,
          message: event.message ?? null,
          status: event.status ?? null,
        }),
      sc.speed,
      (info) => attempts.push({ provider: info.provider, model: info.model, attempt: info.attempt }),
      sc.at,
    )) {
      chunks.push(typeof chunk === "string" ? chunk : String(chunk));
    }
  } catch (err) {
    error = {
      message: err instanceof Error ? err.message : String(err),
      status: apiErrorStatus(err) ?? null,
      aborted: isAbortError(err),
    };
  } finally {
    Object.assign(console, realConsole);
  }

  const record = { k: "stream", name: sc.name, primary: sc.primary, model: sc.model };
  for (const key of ["prompt", "messages", "maxTokens", "image", "mimeType", "reasoningEffort", "cancel", "keys", "enabled", "speed", "at", "sick"]) {
    if (sc[key] !== undefined) record[key] = sc[key];
  }
  if (record.prompt === undefined) record.prompt = "Q";
  // The failures the scenario starts with, with the instant they happened.
  if (sick.length > 0) record.sick = sick;
  record.responses = responses;
  record.requests = [...requests];
  record.attempts = attempts;
  record.fallbacks = fallbacks;
  record.chunks = chunks;
  record.error = error;
  records.push(record);
}

const HISTORY = [
  { role: "user", content: "first question" },
  { role: "assistant", content: "first answer" },
  { role: "user", content: "second question — with \"quotes\" and \\ backslash" },
];

// --- One provider answering --------------------------------------------------
const MODELS = {
  groq: "openai/gpt-oss-120b",
  gemini: "gemini-3.6-flash",
  openrouter: "openrouter/auto",
  nvidia: "z-ai/glm-5.3-flash",
  requesty: "nvidia/nemotron-3-ultra-550b-a55b",
  cohere: "command-a-plus-05-2026",
  huggingface: "zai-org/GLM-5.3-Flash",
  openai: "gpt-5.6-sol",
  anthropic: "claude-sonnet-5",
  grok: "grok-4.6",
};
const isProxy = (p) => p === "nvidia" || p === "anthropic" || p === "requesty" || p === "cohere" || p === "huggingface";

const NON_STREAM_BODIES = {
  nvidia: JSON.stringify({ choices: [{ message: { content: "Hello — 日本語 🎯" } }] }),
  requesty: JSON.stringify({ choices: [{ message: { content: "Hello — 日本語 🎯" } }] }),
  cohere: JSON.stringify({ choices: [{ message: { content: "Hello — 日本語 🎯" } }] }),
  huggingface: JSON.stringify({ choices: [{ message: { content: "Hello — 日本語 🎯" } }] }),
  anthropic: JSON.stringify({ content: [{ type: "text", text: "Hello — 日本語 🎯" }] }),
};

for (const p of ALL) {
  const model = MODELS[p];
  const keys = { [p]: `k-${p}` };
  const streaming = !isProxy(p);
  const body = !streaming ? NON_STREAM_BODIES[p] : p === "gemini" ? GEMINI_BODY : STREAM_BODY;

  await run({
    name: `${p} answers`,
    primary: p,
    model,
    keys,
    responses: [ok(body, streaming ? { cuts: oddCuts(body) } : {})],
  });
  await run({
    name: `${p} answers with the conversation before it`,
    primary: p,
    model,
    keys,
    messages: HISTORY,
    prompt: "the question — with \"quotes\", a \\ backslash and \n a newline",
    maxTokens: 600,
    responses: [ok(body, streaming ? { cuts: oddCuts(body) } : {})],
  });
  await run({
    name: `${p} is sent a model with spaces in its name`,
    primary: p,
    model: `  ${model.replace("/", " / ")}\t`,
    keys,
    responses: [ok(body, streaming ? { cuts: oddCuts(body) } : {})],
  });

  // What the provider says when it refuses.
  const refusals = streaming
    ? [
        [400, '{"error":{"message":"bad request"}}', "Bad Request"],
        [401, '{"error":{"message":"invalid api key"}}', "Unauthorized"],
        [403, '{"error":{"message":"no access"}}', "Forbidden"],
        [404, '{"error":{"message":"model not found"}}', "Not Found"],
        [429, '{"error":{"message":"rate limit"}}', "Too Many Requests"],
        [500, "Internal Server Error", "Internal Server Error"],
        [503, '{"error":{}}', "Service Unavailable"],
        [502, '{"error":{"message":""}}', "Bad Gateway"],
        [418, '{"error":{"message":123}}', "I am a teapot"],
        [400, '{"error":"boom"}', "Bad Request"],
        [400, '{"error":{"message":{"a":1}}}', "Bad Request"],
        [400, '{"error":{"message":null}}', "Bad Request"],
        [400, "[]", "Bad Request"],
        [400, '"just text"', "Bad Request"],
        [400, "null", "Bad Request"],
        [400, '{"error":{"message":"  "}}', "Bad Request"],
        [400, '{"error":{"message":true}}', "Bad Request"],
        [400, '{"error":{"message":["a","b"]}}', "Bad Request"],
        [400, '{"error":{"message":"bad \\u00e9\\ud83d\\ude00 request"}}', "Bad Request"],
        [400, '{"error":{"message":"truncated"', "Bad Request"],
        [400, "", "Bad Request"],
      ]
    : [
        [400, '{"error":{"message":"bad request"}}'],
        [401, '{"error":{"message":"invalid api key"}}'],
        [403, '{"error":{"message":"no access"}}'],
        [404, '{"error":{"message":"model not found"}}'],
        [429, '{"error":{"message":"rate limit"}}'],
        [500, '{"error":{"type":"server_error"}}'],
        [503, '{"message":"overloaded"}'],
        [502, '{"detail":"upstream is down"}'],
        [418, '{"error":{"message":"  "}}'],
        [400, '{"error":{}}'],
        [400, "not json at all"],
        [400, "null"],
        [400, '{"error":{"message":123}}'],
        [400, '{"error":{"message":"bad \\u00e9\\ud83d\\ude00 request"}}'],
        [400, ""],
        [201, NON_STREAM_BODIES[p]],
        [299, NON_STREAM_BODIES[p]],
        [204, ""],
      ];
  for (const [status, refusal, statusText] of refusals) {
    const spec = fail(status, refusal, statusText);
    await run({
      name: `${p} refuses with ${status}: ${refusal.slice(0, 40)}`,
      primary: p,
      model,
      keys,
      // Gemini steps its generation config down twice on a 400 before
      // giving up (see gemini.ts), so its refusal is queued three times.
      // Gemini and NVIDIA also retry a 404 once against a model from the
      // key's listing (see gemini.ts/nvidia.ts), so their 404 is queued
      // twice: the retry's refusal is what they finally throw.
      responses:
        p === "gemini" && status === 400
          ? [spec, spec, spec]
          : (p === "gemini" || p === "nvidia") && status === 404
            ? [spec, spec]
            : [spec],
    });
  }

  // A success that carries nothing to show.
  const empty = streaming
    ? [
        sse([openaiChunk(""), "data: [DONE]\n\n"]),
        sse(["data: {}\n\n", openaiChunk({ text: "x" })]),
        sse([{ choices: [] }]),
        sse([{ choices: "text" }]),
        sse([{ choices: [{ delta: {} }] }]),
        sse([{ choices: [{ delta: { content: 0 } }] }]),
        sse([{ choices: [{ delta: { content: false } }] }]),
        sse([{ choices: [{ delta: { content: { a: 1 } } }] }]),
        sse([{ choices: [{ delta: { content: ["a", "b"] } }] }]),
        sse([{ choices: [{ delta: { content: 12.5 } }] }]),
        sse([openaiChunk("only")]),
        "",
        ...(p === "gemini"
          ? [
              sse([geminiChunk("")]),
              sse([geminiChunk({ text: "x" })]),
              sse([{ candidates: [] }]),
              sse([{ candidates: "text" }]),
              sse([{ candidates: [{ content: {} }] }]),
              sse([{ candidates: [{ content: { parts: [] } }] }]),
              sse([{ candidates: [{ content: { parts: [{}] } }] }]),
              sse([{ candidates: [{ content: { parts: [{ text: 0 }] } }] }]),
              sse([{ candidates: [{ content: { parts: [{ text: false }] } }] }]),
              sse([{ candidates: [{ content: { parts: [{ text: { a: 1 } }] } }] }]),
              sse([{ candidates: [{ content: { parts: [{ text: ["a", "b"] }] } }] }]),
              sse([{ candidates: [{ content: { parts: [{ text: 12.5 }] } }] }]),
              sse([geminiChunk("only")]),
              "data: [DONE]\n\n",
              "data:",
              "data: ",
            ]
          : []),
      ]
    : [
        "{}",
        '{"choices":[]}',
        '{"choices":[{"message":{}}]}',
        '{"choices":[{"message":{"content":""}}]}',
        '{"choices":[{"message":{"content":0}}]}',
        '{"choices":[{"message":{"content":{"a":1}}}]}',
        "",
        "null",
        "[]",
        "5",
        '"text"',
      ];
  for (const [index, nothing] of empty.entries()) {
    await run({
      name: `${p} answers with nothing to show (${index})`,
      primary: p,
      model,
      keys,
      responses: [ok(nothing, streaming ? { cuts: oddCuts(nothing) } : {})],
    });
  }

  // The network.
  const network = [
    { throw: { name: "TypeError", message: "Failed to fetch" } },
    { throw: { message: "getaddrinfo ENOTFOUND api.example.com" } },
    { throw: { message: "" } },
    { throw: { name: "TimeoutError", message: "The operation timed out" } },
    { throw: { name: "AbortError", message: "The operation was aborted" } },
    { throw: { name: "TimeoutError", message: "The operation timed out" }, cancel: true },
    { throw: { name: "AbortError", message: "The operation was aborted" }, cancel: true },
  ];
  for (const [index, net] of network.entries()) {
    await run({
      name: `${p} cannot be reached (${index})`,
      primary: p,
      model,
      keys,
      cancel: net.cancel,
      responses: [net],
    });
  }

  // The connection drops after some of the answer has been shown. Only a
  // streamed answer can be partly shown; the other two fail as a whole.
  if (streaming) {
    await run({
      name: `${p} drops after two pieces`,
      primary: p,
      model,
      keys,
      responses: [
        ok(body, { cuts: afterFirstLine(body), failAfter: 2, throw: { message: "network changed" } }),
      ],
    });
    await run({
      name: `${p} times out after two pieces`,
      primary: p,
      model,
      keys,
      responses: [
        ok(body, {
          cuts: afterFirstLine(body),
          failAfter: 2,
          throw: { name: "TimeoutError", message: "The operation timed out" },
        }),
      ],
    });
  } else {
    await run({
      name: `${p} drops while the answer is on its way`,
      primary: p,
      model,
      keys,
      responses: [{ throw: { message: "socket hang up" } }],
    });
  }

  // A screenshot.
  const images = ["data:image/jpeg;base64,/9j/4AAQSkZJRg==", "iVBORw0KGgoAAAANSUhEUg==", "data:image/png;base64,", ",", ""];
  for (const [index, image] of images.entries()) {
    await run({
      name: `${p} is sent a screenshot (${index})`,
      primary: p,
      model,
      keys,
      image,
      responses: [ok(body, streaming ? { cuts: oddCuts(body) } : {})],
    });
  }
  await run({
    name: `${p} is sent a screenshot of another type`,
    primary: p,
    model,
    keys,
    image: "data:image/webp;base64,UklGRg==",
    mimeType: "image/webp",
    responses: [ok(body, streaming ? { cuts: oddCuts(body) } : {})],
  });
}

// A model that is gone (retired, or never on this account) is replaced
// from the account's own listing instead of failing the answer.
await run({
  name: "nvidia asks the listing for another model after a 410",
  primary: "nvidia",
  model: MODELS.nvidia,
  keys: { nvidia: "k-nvidia" },
  responses: [fail(410, '{"error":{"message":"model retired"}}'), ok(NON_STREAM_BODIES.nvidia)],
});
await run({
  name: "gemini asks the listing for another model after a 404",
  primary: "gemini",
  model: MODELS.gemini,
  keys: { gemini: "k-gemini" },
  responses: [
    fail(404, '{"error":{"message":"model not found"}}', "Not Found"),
    ok(sse([geminiChunk("Hel"), geminiChunk("lo")])),
  ],
});

// --- Gemini ------------------------------------------------------------------
await run({
  name: "gemini retries without thinking when the model rejects it",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "k-gemini" },
  responses: [
    fail(400, '{"error":{"message":"thinkingConfig is not supported for this model"}}', "Bad Request"),
    ok(sse([geminiChunk("retried")])),
  ],
});
await run({
  // Google's 400 for a refused thinkingBudget is a bare "Request contains
  // an invalid argument" — it never names the field, which is why the
  // step-down keys on the status alone now.
  name: "gemini retries a 400 that does not mention thinking",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "k-gemini" },
  responses: [
    fail(400, '{"error":{"message":"Request contains an invalid argument."}}', "Bad Request"),
    ok(sse([geminiChunk("retried")])),
  ],
});
await run({
  name: "gemini drops the sampling parameters when the stepped-down request is still refused",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "k-gemini" },
  responses: [
    fail(400, '{"error":{"message":"Request contains an invalid argument."}}', "Bad Request"),
    fail(400, '{"error":{"message":"Request contains an invalid argument."}}', "Bad Request"),
    ok(sse([geminiChunk("retried")])),
  ],
});
await run({
  name: "gemini gives up after stepping down twice",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "k-gemini" },
  responses: [
    fail(400, '{"error":{"message":"Thinking budget is invalid"}}', "Bad Request"),
    fail(400, '{"error":{"message":"thinkingConfig is still wrong"}}', "Bad Request"),
    fail(400, '{"error":{"message":"final refusal"}}', "Bad Request"),
  ],
});
await run({
  name: "a chosen model the catalog no longer lists is replaced by the stand-in model",
  primary: "gemini",
  model: "gemini-3.1-pro-preview",
  keys: { gemini: "k-gemini" },
  responses: [ok(sse([geminiChunk("from the stand-in")]))],
});
for (const [index, message] of [
  "Resource has been exhausted (e.g. check quota). Quota exceeded for quota metric per day",
  "You exceeded your per-day quota",
  "per day limit reached",
  "Per-Day requests",
  "PERDAY",
  "Daily limit",
  "dAiLy",
  "too many requests per minute",
  "rate limit",
  "Requests per  day",
  "Requests per\u00a0day",
  "Requests per\ufeffday",
  "Requests perday",
  "Requests per--day",
  "superday",
  "",
].entries()) {
  await run({
    name: `gemini is rate limited (${index})`,
    primary: "gemini",
    model: "gemini-3.6-flash",
    keys: { gemini: "k-gemini" },
    responses: [fail(429, JSON.stringify({ error: { message } }), "Too Many Requests")],
  });
}
await run({
  name: "gemini reads the last line when it has no newline",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "k-gemini" },
  responses: [ok(sse([geminiChunk("one")]) + `data: ${JSON.stringify(geminiChunk("two"))}`)],
});
await run({
  name: "gemini reads the last line when it is cut in two",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "k-gemini" },
  responses: [
    ok(sse([geminiChunk("one")]) + `data: ${JSON.stringify(geminiChunk("two — 日本語"))}`, {
      cuts: [20, 60, 61, 62, 63, 64, 65, 66],
    }),
  ],
});
await run({
  name: "gemini skips a last line that is not data",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "k-gemini" },
  responses: [ok(`${sse([geminiChunk("one")])}\ndata:{JSON.stringify(geminiChunk("no space"))}`)],
});
await run({
  name: "gemini reads the first part of an answer only",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "k-gemini" },
  responses: [ok(sse([{ candidates: [{ content: { parts: [{ text: "first" }, { text: "second" }] } }] }]))],
});
await run({
  name: "gemini is sent a key with spaces",
  primary: "gemini",
  model: "gemini-3.6-flash",
  keys: { gemini: "  AQ.key with spaces  " },
  responses: [ok(sse([geminiChunk("ok")]))],
});

// --- Groq --------------------------------------------------------------------
for (const [index, model] of ["openai/gpt-oss-120b", "openai/gpt-oss-20b", "llama-3.3-70b-versatile", "gpt-oss-120b", "GPT-OSS-120B"].entries()) {
  for (const effort of ["low", "medium", "high"]) {
    await run({
      name: `groq is asked for ${effort} reasoning (${index})`,
      primary: "groq",
      model,
      keys: { groq: "k-groq" },
      reasoningEffort: effort,
      responses: [ok(sse([openaiChunk("ok")]))],
    });
  }
}
await run({
  name: "groq is sent a screenshot and a reasoning effort",
  primary: "groq",
  model: "openai/gpt-oss-20b",
  keys: { groq: "k-groq" },
  image: "iVBORw0KGgo=",
  reasoningEffort: "low",
  maxTokens: 1200,
  responses: [ok(sse([openaiChunk("ok")]))],
});
await run({
  name: "groq has no key",
  primary: "groq",
  model: "openai/gpt-oss-120b",
  keys: {},
  responses: [ok(sse([openaiChunk("never asked")]))],
});

// --- OpenAI, Grok ------------------------------------------------------------
for (const p of ["openai", "grok"]) {
  await run({
    name: `${p} is sent a screenshot and the conversation`,
    primary: p,
    model: MODELS[p],
    keys: { [p]: `k-${p}` },
    image: "data:image/jpeg;base64,/9j/4AAQSkZJRg==",
    messages: HISTORY,
    responses: [ok(sse([openaiChunk("ok")]))],
  });
  await run({
    name: `${p} has no key`,
    primary: p,
    model: MODELS[p],
    keys: {},
    responses: [ok(sse([openaiChunk("never asked")]))],
  });
  await run({
    name: `${p} keeps the last line it was given`,
    primary: p,
    model: MODELS[p],
    keys: { [p]: `k-${p}` },
    responses: [ok(sse([openaiChunk("one")]) + `data: ${JSON.stringify(openaiChunk("two"))}`)],
  });
}

// --- OpenRouter --------------------------------------------------------------
for (const [index, model] of [
  "openrouter/auto",
  "cohere/north-mini-code:free",
  "some/retired-model:free",
  "",
  "auto",
  "openrouter/Auto",
].entries()) {
  await run({
    name: `openrouter is asked for a model (${index})`,
    primary: "openrouter",
    model,
    keys: { openrouter: "k-openrouter" },
    responses: [ok(sse([openaiChunk("ok")]))],
  });
}
await run({
  name: "openrouter has no key",
  primary: "openrouter",
  model: "openrouter/auto",
  keys: {},
  responses: [ok(sse([openaiChunk("never asked")]))],
});
await run({
  name: "openrouter has a blank key",
  primary: "openrouter",
  model: "openrouter/auto",
  keys: { openrouter: "   " },
  responses: [ok(sse([openaiChunk("never asked")]))],
});
await run({
  name: "openrouter is sent a key with spaces",
  primary: "openrouter",
  model: "openrouter/auto",
  keys: { openrouter: "  sk-or-v1 key  " },
  responses: [ok(sse([openaiChunk("ok")]))],
});
await run({
  name: "openrouter is sent a screenshot and a token limit",
  primary: "openrouter",
  model: "cohere/north-mini-code:free",
  keys: { openrouter: "k-openrouter" },
  image: "data:image/jpeg;base64,/9j/4AAQSkZJRg==",
  maxTokens: 300,
  messages: HISTORY,
  responses: [ok(sse([openaiChunk("ok")]))],
});
for (const [status, body] of [
  [401, '{"error":{"message":"No auth credentials found"}}'],
  [401, "not json"],
  [403, '{"error":{"message":"no access"}}'],
]) {
  await run({
    name: `openrouter refuses with ${status}: ${body}`,
    primary: "openrouter",
    model: "openrouter/auto",
    keys: { openrouter: "k-openrouter" },
    responses: [fail(status, body, status === 401 ? "Unauthorized" : "Forbidden")],
  });
}

// --- NVIDIA and Anthropic ----------------------------------------------------
await run({
  name: "nvidia is sent a screenshot",
  primary: "nvidia",
  model: MODELS.nvidia,
  keys: { nvidia: "k-nvidia" },
  image: "data:image/png;base64,iVBORw0KGgo=",
  messages: HISTORY,
  responses: [ok(NON_STREAM_BODIES.nvidia)],
});
await run({
  name: "anthropic is sent a screenshot",
  primary: "anthropic",
  model: MODELS.anthropic,
  keys: { anthropic: "k-anthropic" },
  image: "iVBORw0KGgo=",
  mimeType: "image/jpeg",
  messages: HISTORY,
  responses: [ok(NON_STREAM_BODIES.anthropic)],
});
await run({
  name: "anthropic skips its thinking block and reads the text",
  primary: "anthropic",
  model: MODELS.anthropic,
  keys: { anthropic: "k-anthropic" },
  responses: [ok(JSON.stringify({ content: [{ type: "thinking", thinking: "hmm" }, { type: "text", text: "second" }] }))],
});
for (const p of ["nvidia", "anthropic"]) {
  await run({
    name: `${p} answers with a number`,
    primary: p,
    model: MODELS[p],
    keys: { [p]: `k-${p}` },
    responses: [ok(p === "nvidia" ? '{"choices":[{"message":{"content":42}}]}' : '{"content":[{"text":42}]}')],
  });
  await run({
    name: `${p} times out in the proxy`,
    primary: p,
    model: MODELS[p],
    keys: { [p]: `k-${p}` },
    responses: [{ throw: { message: `${p === "nvidia" ? "NVIDIA" : "Anthropic"} request timed out after 30s` } }],
  });
  await run({
    name: `${p} has no key`,
    primary: p,
    model: MODELS[p],
    keys: {},
    responses: [ok(NON_STREAM_BODIES[p])],
  });
}

// --- The chain ---------------------------------------------------------------
const answer = (p, text) =>
  p === "gemini"
    ? ok(sse([geminiChunk(text)]))
    : isProxy(p) && p !== "anthropic"
      ? ok(JSON.stringify({ choices: [{ message: { content: text } }] }))
      : p === "anthropic"
        ? ok(JSON.stringify({ content: [{ type: "text", text }] }))
        : ok(sse([openaiChunk(text)]));
const refusal = (p, status, body = '{"error":{"message":"boom"}}', statusText = "Server Error") =>
  isProxy(p) ? fail(status, body) : fail(status, body, statusText);
const twoPieces = (text) => sse([openaiChunk(`${text} one`), openaiChunk(`${text} two`)]);
const dropped = (text, thrown) => ({
  ...ok(twoPieces(text)),
  cuts: afterFirstLine(twoPieces(text)),
  failAfter: 2,
  throw: thrown,
});

await run({
  name: "a 429 moves to the next provider",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  responses: [refusal("groq", 429, '{"error":{"message":"rate limit"}}', "Too Many Requests"), answer("gemini", "from gemini")],
});
await run({
  name: "a 500 moves to the next provider",
  primary: "openai",
  model: MODELS.openai,
  keys: ALL_KEYS,
  responses: [refusal("openai", 500), answer("gemini", "from gemini")],
});
await run({
  name: "a transport failure moves to the next provider",
  primary: "grok",
  model: MODELS.grok,
  keys: ALL_KEYS,
  responses: [{ throw: { name: "TypeError", message: "Failed to fetch" } }, answer("gemini", "from gemini")],
});
await run({
  name: "a timeout moves to the next provider",
  primary: "anthropic",
  model: MODELS.anthropic,
  keys: ALL_KEYS,
  responses: [
    { throw: { name: "TimeoutError", message: "The operation timed out" } },
    answer("grok", "from grok"),
  ],
});
await run({
  name: "a missing model moves to the next provider and is remembered",
  primary: "gemini",
  model: MODELS.gemini,
  keys: ALL_KEYS,
  // Gemini first asks its listing for another model (the second refusal);
  // only when that also fails does the chain move on.
  responses: [refusal("gemini", 404, '{"error":{"message":"model not found"}}', "Not Found"), refusal("gemini", 404, '{"error":{"message":"model not found"}}', "Not Found"), answer("groq", "from groq")],
});
await run({
  name: "the chosen provider answers first even when another is faster",
  primary: "grok",
  model: MODELS.grok,
  keys: ALL_KEYS,
  speed: { "gemini:gemini-3.6-flash": 100, "groq:openai/gpt-oss-120b": 200 },
  at: { "gemini:gemini-3.6-flash": NOW - 1000, "groq:openai/gpt-oss-120b": NOW - 1000 },
  responses: [answer("grok", "from grok")],
});
await run({
  name: "a stand-in answers with its fastest measured standard model",
  primary: "grok",
  model: MODELS.grok,
  keys: ALL_KEYS,
  speed: { "gemini:gemini-3.6-flash": 900, "gemini:gemini-3.8-flash": 300, "gemini:gemini-3.1-flash-lite": 50 },
  at: { "gemini:gemini-3.6-flash": NOW - 1000, "gemini:gemini-3.8-flash": NOW - 1000, "gemini:gemini-3.1-flash-lite": NOW - 1000 },
  responses: [refusal("grok", 500), answer("gemini", "from gemini")],
});
await run({
  name: "a stand-in that cannot see is skipped for a screenshot",
  primary: "openai",
  model: MODELS.openai,
  keys: ALL_KEYS,
  image: "iVBORw0KGgo=",
  speed: { "groq:openai/gpt-oss-120b": 100, "nvidia:openai/gpt-oss-20b": 50 },
  at: { "groq:openai/gpt-oss-120b": NOW - 1000, "nvidia:openai/gpt-oss-20b": NOW - 1000 },
  responses: [refusal("openai", 500), answer("gemini", "from gemini")],
});
await run({
  name: "a screenshot is rerouted before anything is sent",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  image: "iVBORw0KGgo=",
  responses: [answer("gemini", "from gemini")],
});
await run({
  name: "a screenshot is rerouted with auto-switch off",
  primary: "nvidia",
  model: MODELS.nvidia,
  keys: ALL_KEYS,
  enabled: false,
  image: "iVBORw0KGgo=",
  responses: [answer("gemini", "from gemini")],
});
await run({
  name: "nothing is rerouted without a screenshot",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  responses: [answer("groq", "from groq")],
});
await run({
  name: "with auto-switch off the chosen provider is the only one",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  enabled: false,
  responses: [refusal("groq", 429, '{"error":{"message":"rate limit"}}', "Too Many Requests")],
});
await run({
  name: "with auto-switch off a screenshot falls back only to a provider that can see",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  enabled: false,
  image: "iVBORw0KGgo=",
  responses: (order) => order.map((p) => refusal(p, 500)),
});
await run({
  name: "every provider fails",
  primary: "gemini",
  model: MODELS.gemini,
  keys: ALL_KEYS,
  responses: (order) => order.map((p) => refusal(p, 503, '{"error":{"message":"overloaded"}}', "Service Unavailable")),
});
await run({
  name: "the only provider fails",
  primary: "gemini",
  model: MODELS.gemini,
  keys: { gemini: "k-gemini" },
  responses: [refusal("gemini", 500)],
});
await run({
  name: "the only provider is the one that answers",
  primary: "gemini",
  model: MODELS.gemini,
  keys: { gemini: "k-gemini" },
  responses: [answer("gemini", "alone")],
});
await run({
  name: "no key at all",
  primary: "openai",
  model: MODELS.openai,
  keys: {},
  responses: [refusal("openai", 401, '{"error":{"message":"no key"}}', "Unauthorized")],
});
await run({
  name: "a failure after text is shown is not retried",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  responses: [dropped("shown", { message: "network changed" }), answer("gemini", "never asked")],
});
await run({
  name: "the user stops the answer",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  cancel: true,
  responses: [
    { throw: { name: "AbortError", message: "The operation was aborted" } },
    answer("gemini", "never asked"),
  ],
});
await run({
  name: "the user stops the answer after text is shown",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  cancel: true,
  responses: [
    dropped("shown", { name: "AbortError", message: "The operation was aborted" }),
    answer("gemini", "never asked"),
  ],
});
await run({
  name: "an unhealthy provider goes last",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  sick: [{ p: "gemini", model: MODELS.gemini, ago: 1000 }],
  responses: (order) => order.map((p, i) => (i === order.length - 1 ? answer(p, "from gemini, last") : refusal(p, 500))),
});
await run({
  name: "an unhealthy chosen provider still answers when nothing else does",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  sick: [{ p: "groq", model: MODELS.groq, ago: 1000 }],
  responses: (order) => order.map((p, i) => (i === order.length - 1 ? answer(p, "last resort") : refusal(p, 500))),
});
await run({
  name: "a failure with another key is forgotten",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  sick: [{ p: "gemini", key: "old-key", model: MODELS.gemini, ago: 1000 }],
  responses: [refusal("groq", 500), answer("gemini", "from gemini")],
});
await run({
  name: "a failure that has expired is forgotten",
  primary: "groq",
  model: MODELS.groq,
  keys: ALL_KEYS,
  sick: [{ p: "gemini", model: MODELS.gemini, ago: 10 * 60 * 1000 }],
  responses: [refusal("groq", 500), answer("gemini", "from gemini")],
});
await run({
  name: "the chain gives up in the order the providers were tried",
  primary: "openrouter",
  model: MODELS.openrouter,
  keys: ALL_KEYS,
  responses: (order) => order.map((p) => refusal(p, 429, '{"error":{"message":"slow down"}}', "Too Many Requests")),
});
await run({
  name: "a sticky failure is remembered for the next answer",
  primary: "gemini",
  model: MODELS.gemini,
  keys: ALL_KEYS,
  responses: (order) => order.map((p, i) => (i === 0 ? refusal(p, 401, '{"error":{"message":"bad key"}}', "Unauthorized") : refusal(p, 500))),
});

// --- Write -------------------------------------------------------------------
const output = `${records.map((record) => JSON.stringify(record)).join("\n")}\n`;

if (check) {
  // A checkout on Windows has carriage returns at the end of every line.
  const current = readFileSync(outFile, "utf8").replace(/\r\n/g, "\n");
  if (current !== output) {
    console.error(`The AI stream fixture is out of date (${outFile}). Run: node scripts/gen-ai-stream-fixture.mjs`);
    process.exit(1);
  }
  console.log(`The AI stream fixture is up to date (${records.length} scenarios).`);
} else {
  writeFileSync(outFile, output);
  console.log(`Wrote ${records.length} scenarios to ${outFile}.`);
}
