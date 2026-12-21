#!/usr/bin/env node
// Writes the fixture the Rust store's import of the Electron app is checked
// against.
//
// `electron-store` 8.2.0 writes its file with `conf` 10.2.0: sixteen random
// bytes of initialisation vector, a colon, and the JSON encrypted with
// AES-256-CBC under PBKDF2-HMAC-SHA512 of the encryption key, salted with the
// initialisation vector read as text. This script writes files exactly that
// way, with vectors that cover every way sixteen random bytes can be read as
// text, to rust/crates/cloakiq-core/tests/fixtures/electron-store.jsonl:
//
//   {"k":"vector","iv":"<hex>","salt":"<text>","key":"<hex>","file":"<hex>","plain":"{...}"}
//   {"k":"full",  ... the same, for a whole store }
//
// Run it again only if the Electron app's store format changes:
//
//   node scripts/gen-store-fixture.mjs            write the fixture
//   node scripts/gen-store-fixture.mjs --check    fail if it is out of date
import { createCipheriv, pbkdf2Sync } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const outFile = join(root, "rust/crates/cloakiq-core/tests/fixtures/electron-store.jsonl");
const check = process.argv.includes("--check");
const KEY = "cloakiq-secure-key-v1";

function seal(kind, iv, plain) {
  const salt = iv.toString();
  const derived = pbkdf2Sync(KEY, salt, 10000, 32, "sha512");
  const cipher = createCipheriv("aes-256-cbc", derived, iv);
  const file = Buffer.concat([
    iv,
    Buffer.from(":"),
    cipher.update(Buffer.from(plain)),
    cipher.final(),
  ]);
  return {
    k: kind,
    iv: iv.toString("hex"),
    salt,
    key: derived.toString("hex"),
    file: file.toString("hex"),
    plain,
  };
}

// --- The initialisation vectors. -------------------------------------------
const A = 0x41;
const padded = (bytes) => Buffer.concat([Buffer.from(bytes), Buffer.alloc(16 - bytes.length, A)]);
const after = (bytes) => Buffer.concat([Buffer.alloc(16 - bytes.length, A), Buffer.from(bytes)]);

// A small generator with a fixed seed, so the fixture is the same on every run.
let seed = 0x51ed270b;
function random() {
  seed ^= seed << 13;
  seed ^= seed >>> 17;
  seed ^= seed << 5;
  return seed >>> 0;
}

const VECTORS = [
  Buffer.from("0123456789abcdef"),
  Buffer.alloc(16, 0),
  Buffer.alloc(16, 0xff),
  Buffer.from("éééé€😀a", "utf8"),
  Buffer.from("東京😀😀ab", "utf8"),
  after([0xc3]), // a two-byte sequence cut off by the end
  after([0xe2, 0x82]), // a three-byte sequence cut off by the end
  after([0xf0, 0x9f, 0x98]), // a four-byte sequence cut off by the end
  padded([0xc3, A]), // a two-byte sequence cut off by a letter
  padded([0xe2, 0x82, A]), // a three-byte sequence cut off by a letter
  padded([0xf0, 0x9f, 0x98, A]), // a four-byte sequence cut off by a letter
  padded([0x80]), // a continuation byte with nothing before it
  padded([0xc0, 0x80]), // an overlong encoding of U+0000
  padded([0xc1, 0xbf]), // an overlong encoding
  padded([0xe0, 0x80, 0x80]), // an overlong three-byte encoding
  padded([0xed, 0xa0, 0x80]), // a surrogate
  padded([0xf4, 0x90, 0x80, 0x80]), // beyond U+10FFFF
  padded([0xf5, 0x80, 0x80, 0x80]), // a byte that never starts a sequence
  padded([0xff, 0xfe, 0xfd]),
  padded([0xc3, 0xa9, 0xc3, 0xa9, 0xc3, 0xa9, 0xc3, 0xa9, 0xc3, 0xa9, 0xc3, 0xa9, 0xc3, 0xa9, 0xc3]),
  padded([0xe2, 0x82, 0xac, 0xf0, 0x9f, 0x98, 0x80, 0xc3, 0xa9, 0x41, 0xe2, 0x82]),
];
for (let n = 0; n < 32; n++) {
  const iv = Buffer.alloc(16);
  for (let i = 0; i < 16; i++) iv[i] = random() & 0xff;
  VECTORS.push(iv);
}

// --- The stores. -----------------------------------------------------------
const SMALL = JSON.stringify({ settings: { activeProvider: "groq" } });
const FULL = JSON.stringify(
  {
    windowSize: { width: 820, height: 640 },
    shortcuts: {
      captureAndSolve: "CommandOrControl+E",
      solve: "CommandOrControl+Shift+A",
      toggleVisibility: "CommandOrControl+B",
      startOver: "CommandOrControl+G",
      nextQuestion: "CommandOrControl+N",
      manualSend: "CommandOrControl+0",
      prevQuestion: "CommandOrControl+8",
      nextQuestionPage: "CommandOrControl+2",
    },
    settings: {
      activeProvider: "gemini",
      activeModel: "gemini-3.5-flash",
      interviewType: "dsa",
      language: "python",
      apiKeys: { gemini: "AIza-test", openai: "", anthropic: "sk-ant-test", groq: "gsk-test" },
      disabledProviders: ["grok"],
      deepgramApiKey: "dg-test",
      deepgramLanguage: "multi",
      customInstructions: "Be concise.",
      autoSwitchProvider: false,
      micDeviceId: "default",
      transcriptionEngine: "deepgram",
      opacity: 0.8,
      autoAI: true,
      autoScroll: false,
      autoJumpAnswers: true,
      hedgeAnswers: false,
      audio16k: true,
      modelSpeed: { "gemini:gemini-3.6-flash": 412.5 },
      modelSpeedAt: { "gemini:gemini-3.6-flash": 1796293800000 },
      modelChosen: { gemini: true },
      answerFontSize: 20,
      autoStartMeetings: true,
      detectorLog: true,
    },
    history: [
      {
        id: "session-1",
        timestamp: 1796293800000,
        solution: "First answer",
        provider: "gemini",
        model: "gemini-3.6-flash",
        interviewType: "live-interview",
        mode: "call",
        companyName: "Acme",
        position: "Engineer",
        durationSeconds: 95,
        featuresUsed: ["ai-answer", "chat"],
        qaHistory: [
          {
            id: "qa-1",
            question: "Why Rust?",
            answer: "Because of the borrow checker.",
            feature: "ai-answer",
            timestamp: 1796293805000,
            latency: {
              id: "qa-1",
              kind: "live",
              detectedAt: 1796293804000,
              requestAt: 1796293804012,
              firstTokenAt: 1796293804422,
              doneAt: null,
              provider: "gemini",
              model: "gemini-3.6-flash",
              fallback: true,
              reason: "quota",
              hedged: false,
              firstTokenMs: 410,
              totalMs: null,
              detectToRequestMs: 12,
            },
            vote: "up",
            marked: true,
          },
        ],
        transcript: [
          { at: 1796293801000, text: "why rust" },
          { at: 1796293810000, text: "and why not" },
        ],
        notes: "## Summary\nA short call.",
      },
    ],
    savedProfile: {
      fullName: "Ada Lovelace",
      email: "ada@example.com",
      phone: "+44 20 7946 0000",
      location: "London, UK",
      summary: "Backend engineer.",
      skills: "Rust, Go",
      experience: "Engineer at Acme",
      projects: "LedgerLite",
      education: "BSc Mathematics",
      certifications: "AWS",
      linkedin: "linkedin.com/in/adalovelace",
      github: "github.com/adalovelace",
    },
  },
  undefined,
  "\t",
);

const lines = [
  ...VECTORS.map((iv) => seal("vector", iv, SMALL)),
  seal("full", VECTORS[VECTORS.length - 3], FULL),
];
const output = `${lines.map((record) => JSON.stringify(record)).join("\n")}\n`;

if (check) {
  // A checkout on Windows has carriage returns at the end of every line.
  const current = readFileSync(outFile, "utf8").replace(/\r\n/g, "\n");
  if (current !== output) {
    console.error("The Electron store fixture is out of date. Run: node scripts/gen-store-fixture.mjs");
    process.exit(1);
  }
  console.log(`The Electron store fixture is up to date (${lines.length} files).`);
} else {
  writeFileSync(outFile, output);
  console.log(`Wrote ${lines.length} files to ${outFile}`);
}
