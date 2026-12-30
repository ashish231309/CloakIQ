#!/usr/bin/env node
// Writes the fixture the Rust key tests are checked against.
//
// `testApiKey` in src/pages/ApiSetupPage.tsx is the reference: what each
// provider is asked when its key is tried, and what the user is told. This
// script runs it over a fixed set of answers and writes what it produced to
// rust/crates/cloakiq-core/tests/fixtures/keys-parity.jsonl, one JSON object
// per line. Each record is one test:
//
//   p        the provider the key belongs to
//   key      the key as it was typed
//   model    the model chosen in the settings, or null for none
//   status   the HTTP status the provider answers with
//   body     the body it answers with
//   network  true when nothing answers at all
//   timeout  the time the test asked to be given, in ms, or null when the
//            Electron main process is the one that sets it
//   req      the request that was made, or null when none was:
//              via "fetch"      url, method, headers, and body (text) or
//                               bodyBytes (a sound file)
//              via "nvidia"     the key the proxy is given
//              via "anthropic"  the key and the body the proxy is given
//   out      { status: "valid" | "invalid", message }
//
// The two providers the page reaches through the Electron main process are
// recorded as what the page hands the proxy; what the proxy then sends is in
// electron/ipc.ts, and the Rust test knows it.
//
// Run it again after changing the TypeScript, then run the Rust tests:
// `node scripts/gen-keys-fixture.mjs && (cd rust && cargo test)`.
//
//   node scripts/gen-keys-fixture.mjs            write the fixture
//   node scripts/gen-keys-fixture.mjs --check    fail if it is out of date
import { build } from "esbuild";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const outFile = join(root, "rust/crates/cloakiq-core/tests/fixtures/keys-parity.jsonl");
const check = process.argv.includes("--check");

// --- The reference function, bundled so Node can import it. -----------------
// It is taken from the page as it stands, from its declaration to the first
// line that is only a closing brace. It uses nothing but globals, so it
// needs nothing else from the page.
// A checkout with core.autocrlf=true (the Windows CI runner) gives every
// line a carriage return, which the search for the end of the function below
// would not find. The page is read as if it always had Unix line endings.
const page = readFileSync(join(root, "src/pages/ApiSetupPage.tsx"), "utf8").replace(/\r\n/g, "\n");
const start = page.indexOf("export async function testApiKey(");
const end = start < 0 ? -1 : page.indexOf("\n}\n", start);
if (start < 0 || end < 0) {
  console.error("testApiKey was not found in src/pages/ApiSetupPage.tsx");
  process.exit(1);
}
const source = page.slice(start, end + 3);

const outDir = mkdtempSync(join(tmpdir(), "cloakiq-keys-fixture-"));
await build({
  stdin: {
    contents: source,
    resolveDir: root,
    sourcefile: "keys-fixture-entry.ts",
    loader: "ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile: join(outDir, "keys.mjs"),
  outExtension: { ".js": ".mjs" },
  logLevel: "silent",
});
const { testApiKey } = await import(pathToFileURL(join(outDir, "keys.mjs")).href);
rmSync(outDir, { recursive: true, force: true });

// --- The network, replaced. --------------------------------------------------
let current = null;
let calls = [];
let timeouts = [];

const realTimeout = AbortSignal.timeout;
AbortSignal.timeout = (ms) => {
  timeouts.push(ms);
  return realTimeout(ms);
};

globalThis.fetch = async (url, init) => {
  const call = {
    via: "fetch",
    url: String(url),
    method: init?.method ?? "GET",
    headers: { ...(init?.headers ?? {}) },
  };
  if (typeof init?.body === "string") call.body = init.body;
  else if (init?.body) call.bodyBytes = Array.from(init.body);
  calls.push(call);
  if (current.network) throw new TypeError("Failed to fetch");
  return new Response(current.body, { status: current.status });
};

globalThis.window = {
  cloakiq: {
    nvidiaTestKey: async (apiKey) => {
      calls.push({ via: "nvidia", key: apiKey });
      if (current.network) throw new Error("getaddrinfo ENOTFOUND integrate.api.nvidia.com");
      return {
        ok: current.status >= 200 && current.status < 300,
        status: current.status,
        data: current.body,
      };
    },
    anthropicApiCall: async (apiKey, body) => {
      calls.push({ via: "anthropic", key: apiKey, body: JSON.stringify(body) });
      if (current.network) throw new Error("getaddrinfo ENOTFOUND api.anthropic.com");
      return {
        ok: current.status >= 200 && current.status < 300,
        status: current.status,
        data: current.body,
      };
    },
    requestyApiCall: async (apiKey, body) => {
      calls.push({ via: "requesty", key: apiKey, body: JSON.stringify(body) });
      if (current.network) throw new Error("getaddrinfo ENOTFOUND router.requesty.ai");
      return {
        ok: current.status >= 200 && current.status < 300,
        status: current.status,
        data: current.body,
      };
    },
    cohereApiCall: async (apiKey, body) => {
      calls.push({ via: "cohere", key: apiKey, body: JSON.stringify(body) });
      if (current.network) throw new Error("getaddrinfo ENOTFOUND api.cohere.ai");
      return {
        ok: current.status >= 200 && current.status < 300,
        status: current.status,
        data: current.body,
      };
    },
    huggingfaceTestKey: async (apiKey) => {
      calls.push({ via: "huggingface", key: apiKey });
      if (current.network) throw new Error("getaddrinfo ENOTFOUND router.huggingface.co");
      return {
        ok: current.status >= 200 && current.status < 300,
        status: current.status,
        data: current.body,
      };
    },
  },
};

// --- The cases -----------------------------------------------------------------
const ALL = ["deepgram", "groq", "gemini", "openrouter", "nvidia", "requesty", "cohere", "huggingface", "openai", "anthropic", "grok"];
const KEY = "k-test-123";

// What each provider answers with when the key is good.
const GOOD = {
  deepgram: '{"metadata":{"request_id":"r"},"results":{"channels":[{"alternatives":[{"transcript":""}]}]}}',
  groq: '{"choices":[{"message":{"role":"assistant","content":"hi"}}]}',
  gemini: '{"candidates":[{"content":{"parts":[{"text":"hi"}]}}]}',
  openrouter: '{"data":{"label":"sk-or-v1-test","usage":0,"limit":null}}',
  nvidia: '{"object":"list","data":[{"id":"meta/llama-3.1-8b-instruct"}]}',
  requesty: '{"choices":[{"message":{"role":"assistant","content":"hi"}}]}',
  cohere: '{"choices":[{"message":{"role":"assistant","content":"hi"}}]}',
  huggingface: '{"object":"list","data":[{"id":"zai-org/GLM-5.3-Flash"}]}',
  openai: '{"choices":[{"message":{"role":"assistant","content":"hi"}}]}',
  anthropic: '{"content":[{"type":"text","text":"hi"}]}',
  grok: '{"choices":[{"message":{"role":"assistant","content":"hi"}}]}',
};
// What most providers answer with when the key is not.
const REFUSED = '{"error":{"message":"Something went wrong","type":"invalid_request_error"}}';

const records = [];
const emit = async (c) => {
  current = { status: 200, body: "", network: false, ...c };
  calls = [];
  timeouts = [];
  const out = await testApiKey(current.p, current.key, current.model ?? undefined);
  if (calls.length > 1) throw new Error(`${calls.length} requests for one test`);
  records.push({
    k: "test",
    p: current.p,
    key: current.key,
    model: current.model ?? null,
    status: current.status,
    body: current.body,
    network: current.network,
    timeout: timeouts[0] ?? null,
    req: calls[0] ?? null,
    out,
  });
};

for (const p of ALL) {
  // A good key, with the model the settings have and with none.
  await emit({ p, key: KEY, status: 200, body: GOOD[p] });
  await emit({ p, key: KEY, model: "chosen-model-x", status: 200, body: GOOD[p] });
  await emit({ p, key: KEY, model: "", status: 200, body: GOOD[p] });
  await emit({ p, key: KEY, model: "a model with spaces", status: 200, body: GOOD[p] });
  // The key as it was typed, around the spaces.
  await emit({ p, key: `  ${KEY}\t\n`, status: 200, body: GOOD[p] });
  // Every kind of status.
  for (const status of [200, 201, 202, 299, 301, 302, 399, 400, 401, 403, 404, 422, 429, 500, 502, 503]) {
    await emit({ p, key: KEY, status, body: REFUSED });
  }
  // A refusal with no body, and with a body that is not JSON.
  await emit({ p, key: KEY, status: 401, body: "" });
  await emit({ p, key: KEY, status: 401, body: "Unauthorized" });
  // Nothing answers.
  await emit({ p, key: KEY, network: true, body: GOOD[p] });
}

// Gemini says what its error says, when that is short.
const gemini = (message, status = 400) => ({
  p: "gemini",
  key: KEY,
  status,
  body: JSON.stringify({ error: { message, status: "INVALID_ARGUMENT" } }),
});
const emoji = (n) => "\u{1f600}".repeat(n);
for (const message of [
  "API key not valid",
  "API key not valid. Please pass a valid API key.",
  "1234567890123456789012345",
  "12345678901234567890123456",
  "a".repeat(25),
  "a".repeat(26),
  "a".repeat(200),
  emoji(12),
  emoji(13),
  `${emoji(12)}a`,
  `${emoji(12)}ab`,
  `${emoji(11)}${"é".repeat(3)}`,
  `${emoji(11)}${"é".repeat(4)}`,
  "  spaced  ",
  "line\nbreak",
  "",
  null,
  0,
  7,
  true,
  false,
  ["a"],
  ["a", "b"],
  {},
  { a: 1 },
]) {
  await emit(gemini(message));
}
for (const body of [
  "{}",
  "[]",
  '"text"',
  "123",
  "null",
  "not JSON at all",
  "",
  '{"error":{}}',
  '{"error":null}',
  '{"error":"API key not valid"}',
  '{"error":[]}',
  '{"error":7}',
  '{"error":{"message":""}}',
  '{"error":{"message":0}}',
  '{"error":{"message":false}}',
  '{"error":{"message":[]}}',
  '{"error":{"message":{}}}',
  '{"error":{"message":null},"other":1}',
  '{"other":{"message":"not the error"}}',
]) {
  await emit({ p: "gemini", key: KEY, status: 400, body });
  await emit({ p: "gemini", key: KEY, status: 403, body });
}
// A good key is good whatever the body says.
for (const body of ["null", "not JSON", '{"error":{"message":"API key not valid"}}']) {
  await emit({ p: "gemini", key: KEY, status: 200, body });
}

// OpenRouter's key is good when the answer says what the key may do.
for (const body of [
  '{"data":{"label":"sk-or-v1-test","usage":0}}',
  '{"data":"anything"}',
  '{"data":1}',
  '{"data":true}',
  '{"data":[]}',
  '{"data":{}}',
  '{"data":0.5}',
  "{}",
  '{"data":null}',
  '{"data":""}',
  '{"data":0}',
  '{"data":false}',
  '{"data":{"label":""}}',
  "null",
  "[]",
  '"text"',
  "not JSON",
  "",
]) {
  await emit({ p: "openrouter", key: KEY, status: 200, body });
  // And a refusal is a refusal whatever the body says.
  await emit({ p: "openrouter", key: KEY, status: 401, body });
}

// Keys that are not entered, and providers that are not known.
for (const key of ["", " ", "\t\n", "\u00a0", "\u2003", " \t \n "]) {
  await emit({ p: "gemini", key, status: 200, body: GOOD.gemini });
  await emit({ p: "deepgram", key, status: 200, body: GOOD.deepgram });
}
for (const key of ["k with spaces", "ключ", "🔑", "sk-or-v1-".repeat(20)]) {
  await emit({ p: "openrouter", key, status: 200, body: GOOD.openrouter });
  await emit({ p: "nvidia", key, status: 200, body: GOOD.nvidia });
}
for (const p of ["mistral", "", "Deepgram", "openai ", "nvidia2", "deepgram ", "GROQ", "azure"]) {
  await emit({ p, key: KEY, status: 200, body: "{}" });
}

// --- Write ---------------------------------------------------------------------
const output = `${records.map((record) => JSON.stringify(record)).join("\n")}\n`;

if (check) {
  // A checkout on Windows has carriage returns at the end of every line.
  const currentText = readFileSync(outFile, "utf8").replace(/\r\n/g, "\n");
  if (currentText !== output) {
    console.error(`The keys fixture is out of date (${outFile}). Run: node scripts/gen-keys-fixture.mjs`);
    process.exit(1);
  }
  console.log(`The keys fixture is up to date (${records.length} records).`);
} else {
  writeFileSync(outFile, output);
  const requests = records.filter((record) => record.req).length;
  const valid = records.filter((record) => record.out.status === "valid").length;
  console.log(
    `Wrote ${records.length} records to ${outFile} (${requests} requests, ${valid} valid, ${records.length - requests} with no request).`,
  );
}
