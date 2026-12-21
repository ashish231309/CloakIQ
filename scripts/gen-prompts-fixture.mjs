#!/usr/bin/env node
// Writes the fixture the Rust prompts, notes and transcript export are
// checked against.
//
// The TypeScript in src/lib/prompts.ts, src/lib/notes.ts and
// src/lib/export.ts is the reference. This script runs it over a fixed set
// of sessions, questions, transcripts and times, and writes what it produced
// to rust/crates/cloakiq-core/tests/fixtures/prompts-parity.jsonl, one JSON
// object per line:
//
//   {"k":"sessions","sessions":[null,{"mode":"interview",...},...]}
//   {"k":"live","s":1,"in":"what is a b tree","out":"You are the candidate..."}
//
//   k   what was called            s  index into sessions
//   in  the text it was given      o  [compact, personal]
//   g   index into segment sets    e  index into export inputs
//   out what the TypeScript returned
//
// Run it again after changing the TypeScript, then run the Rust tests:
// `node scripts/gen-prompts-fixture.mjs && (cd rust && cargo test)`.
//
//   node scripts/gen-prompts-fixture.mjs            write the fixture
//   node scripts/gen-prompts-fixture.mjs --check    fail if it is out of date
//
// Times are read in UTC so the file is the same on every machine.
import { build } from "esbuild";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

process.env.TZ = "UTC";
if (new Date(0).getHours() !== 0 || new Date(0).getMinutes() !== 0) {
  // Some platforms only read the time zone when the process starts: start
  // again with it set.
  if (process.env.CLOAKIQ_TZ_SET !== "1") {
    const again = spawnSync(
      process.execPath,
      [fileURLToPath(import.meta.url), ...process.argv.slice(2)],
      {
        stdio: "inherit",
        env: { ...process.env, TZ: "UTC", CLOAKIQ_TZ_SET: "1" },
      },
    );
    process.exit(again.status ?? 1);
  }
  console.error("The clock is not being read in UTC. Run with TZ=UTC.");
  process.exit(1);
}

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const outFile = join(root, "rust/crates/cloakiq-core/tests/fixtures/prompts-parity.jsonl");
const check = process.argv.includes("--check");

// --- The reference modules, bundled so Node can import them. ---------------
// notes.ts also holds the function that calls a model; its imports are
// replaced so that nothing but the text work is bundled.
const outDir = mkdtempSync(join(tmpdir(), "cloakiq-fixture-"));
const stubs = {
  name: "stub-the-model-call",
  setup(b) {
    b.onResolve({ filter: /^\.\/(ai|providerState)$/ }, (args) =>
      args.importer.endsWith("notes.ts") ? { path: args.path, namespace: "stub" } : null,
    );
    b.onLoad({ filter: /.*/, namespace: "stub" }, () => ({
      contents:
        'export const streamWithFallback = () => { throw new Error("not used by the fixture"); };\n' +
        'export const activeProviderKey = () => "";\n' +
        "export const usableApiKeys = () => [];\n",
      loader: "js",
    }));
  },
};
await build({
  entryPoints: [
    join(root, "src/lib/prompts.ts"),
    join(root, "src/lib/notes.ts"),
    join(root, "src/lib/export.ts"),
  ],
  outdir: outDir,
  entryNames: "[name]",
  outExtension: { ".js": ".mjs" },
  bundle: true,
  platform: "node",
  format: "esm",
  target: "node20",
  logLevel: "warning",
  plugins: [stubs],
});
const prompts = await import(pathToFileURL(join(outDir, "prompts.mjs")).href);
const notes = await import(pathToFileURL(join(outDir, "notes.mjs")).href);
const exporter = await import(pathToFileURL(join(outDir, "export.mjs")).href);

// --- The sessions. ---------------------------------------------------------
const PROFILE_FULL = {
  fullName: "Ada Lovelace",
  email: "ada@example.com",
  phone: "+44 20 7946 0000",
  location: "London, UK",
  summary:
    "Backend engineer with eight years building payment systems in Rust and Go. I like small teams and boring technology.",
  skills: "Rust, Go, Postgres, Kafka, Kubernetes, Terraform",
  experience:
    "Senior Engineer at Acme (2019-2025): led the payments ledger team, cut settlement time from 2 days to 15 minutes.\nEngineer at Beta (2017-2019): built the billing API.",
  projects:
    "LedgerLite - an open-source double-entry ledger.\nSharded queue - a Kafka client with exactly-once delivery.",
  education: "BSc Mathematics, University of London, 2017",
  certifications: "AWS Solutions Architect Associate",
  linkedin: "linkedin.com/in/adalovelace",
  github: "github.com/adalovelace",
};
const PROFILE_EMPTY = {
  fullName: "",
  email: "",
  phone: "",
  location: "",
  summary: "",
  skills: "",
  experience: "",
  projects: "",
  education: "",
  certifications: "",
  linkedin: "",
  github: "",
};
const PROFILE_CONTACT = { ...PROFILE_EMPTY, email: "ada@example.com", phone: "123", location: "London" };
// Whitespace of every kind, and fields past their limits.
const PROFILE_MESSY = {
  fullName: "  Ada\u00a0Lovelace  ",
  email: "",
  phone: "",
  location: "\tLondon\n",
  summary: "Line one.\r\nLine two.\r\n\r\n\r\nLine three.\n\n  Indented\ttext  here  ",
  skills: "Rust,  Go,   Postgres\t\tKafka",
  experience: `${"A".repeat(2000)} tail`,
  projects: "word ".repeat(400),
  education: `BSc Mathematics\n${"University of London, ".repeat(40)}`,
  certifications: `Cert one\r\nCert two\r\n${"x".repeat(500)}`,
  linkedin: `linkedin.com/in/${"a".repeat(200)}`,
  github: `https://github.com/${"b".repeat(50)}`,
};
// Every field exactly at its limit, or one past it.
const PROFILE_LONG = {
  fullName: "B".repeat(80),
  email: "",
  phone: "",
  location: "L".repeat(81),
  summary: "S".repeat(600),
  skills: "k".repeat(601),
  experience: "e".repeat(1400),
  projects: "p".repeat(1401),
  education: "d".repeat(350),
  certifications: "c".repeat(351),
  linkedin: "i".repeat(100),
  github: "g".repeat(101),
};
// Emoji count as two characters each, so these sit exactly on the limits.
const PROFILE_EMOJI = {
  ...PROFILE_EMPTY,
  fullName: "😀".repeat(40),
  summary: "😀".repeat(300),
  skills: `ab${"😀".repeat(99)}`,
  experience: "😀".repeat(700),
  education: "😀".repeat(175),
};

const interview = (over = {}) => ({
  mode: "interview",
  companyName: "Acme Corp",
  position: "Senior Backend Engineer",
  language: "English",
  description: "We build payment services.\nYou will work on Rust and Postgres.",
  profile: PROFILE_FULL,
  ...over,
});
const call = (over = {}) => ({
  mode: "call",
  companyName: "Sam",
  position: "A catch-up about the budget",
  language: "English",
  description: "Ask about the Q1 budget and the hiring plan.",
  profile: PROFILE_FULL,
  ...over,
});

const SESSIONS = [
  null,
  interview(),
  interview({ description: "" }),
  interview({ profile: null }),
  interview({ profile: PROFILE_EMPTY }),
  interview({ profile: PROFILE_CONTACT }),
  interview({ profile: PROFILE_MESSY }),
  interview({
    profile: PROFILE_LONG,
    description: `${"The team builds a global payments platform. ".repeat(11)}Apply today.`,
  }),
  interview({ profile: PROFILE_EMOJI, description: "😀".repeat(175) }),
  call(),
  call({ description: "", profile: null }),
  call({ profile: PROFILE_MESSY, description: "x".repeat(400) }),
  (() => {
    const { mode, ...rest } = interview();
    return rest;
  })(),
  interview({ mode: "phone" }),
  interview({ companyName: "", position: "", language: "", description: "", profile: null }),
];
const OPTS = [
  [false, false],
  [false, true],
  [true, false],
  [true, true],
];

// --- The texts. ------------------------------------------------------------
const OPENERS = ["tell me", "walk me", "take us", "talk to me", "speak"];
const PREPOSITIONS = ["about", "through", "over"];
const OBJECTS = [
  "yourself",
  "your resume",
  "your experience",
  "the project",
  "a time when you failed",
  "the codebase",
  "the team",
  "rust",
  "the system design",
];
const YOUR_ADJECTIVES = ["", "most ", "biggest ", "favourite ", "current ", "last ", "key "];
const YOUR_NOUNS = [
  "background",
  "experience",
  "journey",
  "career",
  "resume",
  "cv",
  "profile",
  "education",
  "degree",
  "college",
  "university",
  "studies",
  "project",
  "projects",
  "role",
  "roles",
  "responsibilities",
  "contribution",
  "work",
  "job",
  "jobs",
  "team",
  "manager",
  "company",
  "employer",
  "achievements",
  "accomplishments",
  "challenges",
  "failures",
  "mistakes",
  "strengths",
  "weaknesses",
  "skills",
  "technical stack",
  "stack",
  "expertise",
  "domain",
  "specialization",
  "specialisation",
  "portfolio",
  "github",
  "linkedin",
  "certifications",
  "motivation",
  "interests",
  "goals",
  "aspirations",
  "ambitions",
  "salary",
  "expectations",
  "notice period",
];
const YOU_VERBS = [
  "worked",
  "built",
  "led",
  "managed",
  "designed",
  "implemented",
  "developed",
  "handled",
  "created",
  "used",
  "owned",
  "delivered",
  "shipped",
  "launched",
  "migrated",
  "deployed",
  "optimized",
  "scaled",
  "fixed",
  "solved",
  "faced",
  "dealt",
  "learned",
  "mentored",
  "taught",
  "contributed",
  "collaborated",
  "founded",
  "started",
  "joined",
  "left",
  "quit",
  "studied",
  "graduated",
  "completed",
  "written",
  "tested",
  "debugged",
  "reviewed",
  "maintained",
  "architected",
  "improved",
  "reduced",
  "increased",
  "automated",
  "done",
  "had",
  "been",
  "seen",
];
const YOU_PREFIXES = ["you ", "you've ", "you ever "];
const AUX_SUBJECTS = ["have", "did", "do", "were", "are", "was", "had", "would", "could"];
const AUX_OBJECTS = [
  "ever",
  "before",
  "previously",
  "experience",
  "worked",
  "working",
  "used",
  "using",
  "built",
  "building",
  "handled",
  "faced",
  "managed",
  "led",
  "done",
  "familiar",
  "comfortable",
  "proficient",
  "exposure",
  "hands-on",
];
const FAMILIAR_SUBJECTS = [
  "experience",
  "exposure",
  "worked",
  "working",
  "hands-on",
  "familiar",
  "comfortable",
  "proficient",
];
const FAMILIAR_PREPOSITIONS = ["with", "in", "on", "using", "of"];
const COUNT_OPENERS = ["what's", "what", "which", "how many"];
const COUNT_NOUNS = ["projects", "companies", "roles", "jobs", "internships"];
const COUNT_TAILS = ["have you", "did you", "you", "your"];

const PATTERN_TEXTS = [
  "why do you want",
  "why did you choose",
  "why did you apply",
  "why did you leave",
  "why did you quit",
  "why did you switch",
  "why did you decide",
  "why did you pick",
  "why did you join",
  "why are you leaving",
  "why are you looking",
  "why are you interested",
  "why are you applying",
  "why are you switching",
  "why are you changing",
  "why should we",
  "why us",
  "why this role",
  "why this position",
  "why this job",
  "why this company",
  "why this team",
  "why this domain",
  "why this field",
  "why our company",
  "why our team",
  "why the role",
  "why the position",
  "why the company",
  "why the job",
  "what interests you",
  "what attracted you",
  "what excites you",
  "what motivates you",
  "what drives you",
  "what inspired you",
  "what made you",
  "what do you know about us",
  "what do you know about our company",
  "what do you know about the company",
  "what do you want",
  "what do you expect",
  "what do you like",
  "what do you enjoy",
  "what do you look for",
  "what do you hope",
  "what do you value",
  "what have you",
  "what did you do",
  "what do you work",
  "what are you working",
  "what do you build",
  "what are you building",
  "what do you own",
  "what are you owning",
  "what are you responsible",
  "what do you handle",
  "what are you handling",
  "what do you deliver",
  "where did you study",
  "where did you graduate",
  "where do you work",
  "where did you work",
  "where are you working",
  "where do you live",
  "where are you living",
  "where are you from",
  "where are you based",
  "where are you located",
  "where do you see yourself",
  "strengths",
  "weakness",
  "weaknesses",
  "achievements",
  "accomplishments",
  "proud",
  "leadership",
  "teamwork",
  "disagree",
  "disagreed",
  "a time when",
  "the time you",
  "a time that",
  "situation where",
  "situation when",
  "situation in which",
  "describe a time",
  "describe an instance",
  "describe the project",
  "describe your experience",
  "describe one occasion",
  "describe a challenging bug",
  "describe the conflict",
  "describe a failure",
  "handle a conflict",
  "handled the disagreement",
  "resolve any pressure",
  "dealt with deadlines",
  "manage criticism",
  "handle difficult people",
  "notice period",
  "salary",
  "compensation",
  "ctc",
  "relocate",
  "relocation",
  "when can you join",
  "when can you start",
  "five years",
  "5 years",
  "ten years",
  "10 years",
  "career goals",
  "career plan",
  "career path",
  "career aspirations",
  "years of experience",
  "year of experience",
  "yourself",
  "self-intro",
  "self intro",
  "selfintro",
  "brief intro",
  "quick introduction",
  "short intro",
  "ur background",
];

// Questions about the work, and questions that only look like the ones above.
const TECHNICAL_TEXTS = [
  "what is a binary search tree",
  "explain the CAP theorem",
  "how would you design a rate limiter",
  "write a function to reverse a linked list",
  "what is the time complexity of quicksort",
  "how does a hash map work",
  "what happens when you type a url into the browser",
  "why is quicksort fast",
  "tell me how a b tree works",
  "can you write a function that sorts an array",
  "do you know what a mutex is",
  "what would you do if the server is down",
  "implement a stack using two queues",
  "difference between tcp and udp",
  "what is your opinion on microservices",
  "how do you reverse a string in python",
  "what is the output of this code",
  "which data structure would you use for a cache",
  "is it possible to deadlock here",
  "when should you use a queue",
  "what is your name",
  "what is your email",
  "what is your phone number",
  "what is your address",
  "what is your age",
  "you are going to design a system",
  "have you got a minute",
  "do you have the slides",
  "would you like to continue",
  "could you share your screen",
  "are you ready",
  "was that the plan",
  "tell me about rust",
  "tell me about the company",
  "walk through the code",
  "talk over the design",
  "take over the project",
  "speak over the interviewer",
  "apne baare mein batao",
  "aap kaise ho",
];
const AWKWARD_TEXTS = [
  "",
  "   ",
  " \n\t ",
  "tell   me\nabout\t yourself",
  "TELL ME ABOUT YOURSELF",
  "Tell me about yourself?",
  "Tell me about... your experience",
  "tell me about. about",
  `tell me ${"x".repeat(40)} about`,
  `walk me ${"y".repeat(30)} through`,
  "tell me about yourself and tell me about your projects",
  "your\u017felf",
  "yourKelf",
  "yOuRsElF",
  "tell\u00a0me\u00a0about\u00a0yourself",
  "tell me about yourself\nand what is a b tree",
  "what is a b tree and tell me about yourself",
];

const personalTexts = [
  ...TECHNICAL_TEXTS,
  ...AWKWARD_TEXTS,
  ...PATTERN_TEXTS,
  ...OPENERS.flatMap((opener) =>
    PREPOSITIONS.flatMap((preposition) =>
      OBJECTS.map((object) => `${opener} ${preposition} ${object}`),
    ),
  ),
  ...YOUR_ADJECTIVES.flatMap((adjective) =>
    YOUR_NOUNS.map((noun) => `what is your ${adjective}${noun}`),
  ),
  ...YOU_PREFIXES.flatMap((prefix) => YOU_VERBS.map((verb) => `${prefix}${verb} on it`)),
  ...AUX_SUBJECTS.flatMap((subject) =>
    AUX_OBJECTS.map((object) => `${subject} you ${object} it`),
  ),
  ...FAMILIAR_SUBJECTS.flatMap((subject) =>
    FAMILIAR_PREPOSITIONS.map((preposition) => `${subject} ${preposition} rust`),
  ),
  ...COUNT_OPENERS.flatMap((opener) =>
    COUNT_NOUNS.flatMap((noun) => COUNT_TAILS.map((tail) => `${opener} ${noun} ${tail}`)),
  ),
].filter((text, index, all) => all.indexOf(text) === index);

const LIVE_INPUTS = [
  "what is a binary search tree",
  "tell me about yourself",
  "can you send the file",
  "  \n ",
  'he said "hi" and \\ left ${ctx} {} {0}',
];
const CHAT_INPUTS = ["explain monads", "  hi  ", "what now"];
const FOLLOW_UP_INPUTS = ["and why not", "  why  "];
const TOKEN_TEXTS = ["", "a", "abcd", "abcde", "😀", "a😀b", "é", "x".repeat(1000)];

// --- The transcripts for the notes. ----------------------------------------
const SEGMENT_SETS = [
  [],
  [{ at: 1000, text: "hello there" }],
  [
    { at: 5000, text: "   " },
    { at: 65000, text: "  hello  " },
    { at: 66000, text: "\t" },
    { at: 125000, text: "how are you" },
  ],
  [
    { at: 10000, text: "first" },
    { at: 5000, text: "second" },
  ],
  Array.from({ length: 5 }, (_, n) => ({ at: n * 1000, text: "one two three four" })),
  Array.from({ length: 5 }, (_, n) => ({
    at: n * 1000,
    text: n === 4 ? "one two three" : "one two three four",
  })),
  Array.from({ length: 400 }, (_, n) => ({ at: n * 1000, text: `line number ${n} of the call` })),
  Array.from({ length: 60 }, (_, n) => ({
    at: n * 7000,
    text: `😀 segment ${n} with emoji and a few more words to make it longer`,
  })),
  [{ at: 0, text: "word ".repeat(200) }],
  [
    { at: 0, text: "a".repeat(50) },
    { at: 1000, text: "b".repeat(50) },
    { at: 2000, text: "c".repeat(50) },
  ],
  [
    { at: -5000, text: "before the epoch" },
    { at: 0, text: "at the epoch" },
  ],
  [
    { at: 0, text: "one\ntwo\nthree" },
    { at: 1000, text: "four\tfive" },
    { at: 2000, text: "six\u00a0seven" },
  ],
];
const TRANSCRIPT_LIMITS = [6000, 600, 200, 100, 40];

const WORD_TEXTS = ["", "   ", "one two  three\nfour", "\u00a0a\u00a0b\u00a0", "😀", "a\ufeffb"];
const NOTES_PROMPT_TEXTS = [
  "",
  "T",
  "[00:00] hello\n[00:05] ## Summary\n[00:09] what is rust",
];
const RAW_NOTES = [
  "",
  "   ",
  "  ## Summary\nA call.  ",
  "```markdown\n## Summary\nA call.\n```",
  "```md\n## Summary\nA call.\n```\n",
  "```\n## Summary\nA call.\n```",
  "```MARKDOWN\nx\n```",
  "```\n## Summary\n```\nmore",
  "```js\ncode\n```",
  "```markdownx\ny\n```",
  "```\n\n\nx\n```",
  "```\na\n```\n```\n",
  "```\na\n````",
  "````\nx\n````",
  "```markdown\r\nx\r\n```",
  "```markdown  \n  x  \n```  ",
  "a\n\n\n\n\nb",
  "x".repeat(9000),
  `${"word ".repeat(2000)}end`,
  "```md\n" + "x".repeat(9000) + "\n```",
];

// --- The times and transcripts for the export. -----------------------------
const START = Date.UTC(2026, 11, 3, 10, 30, 0); // 2026-12-03T10:30:00Z
const TIMES = [
  0,
  1000.5,
  START,
  START + 59999,
  START + 60000,
  1767225599000, // 2025-12-31T23:59:59Z
  1767225600000, // 2026-01-01T00:00:00Z
  1835395200000, // 2028-02-29T00:00:00Z
  253402300799999, // 9999-12-31T23:59:59.999Z
  -1,
  -86400000,
];
const DURATIONS = [undefined, 0, -3, 0.5, 7.9, 59, 60, 125, 3599.9, 3600, 3725, 86399, 90061, 1e-9];
const COMPANIES = [
  undefined,
  "",
  "Acme Corp, Ltd.",
  "-- Acme --",
  "Café 東京",
  "A".repeat(60),
  "İstanbul",
  "K",
  "ACME_2026",
  "  spaced  out  ",
  "123",
  "😀",
  `${"a".repeat(39)}-${"b".repeat(10)}`,
  `${"a".repeat(40)}-b`,
  "acme-",
  "-acme",
];
const EXPORTS = [
  { startedAt: START },
  {
    startedAt: START,
    durationSeconds: 125,
    companyName: " Acme ",
    position: "Backend Engineer",
    transcript: [
      { at: START + 30000, text: "  why rust  " },
      { at: START + 40000, text: "   " },
      { at: START + 90000, text: "and why not" },
    ],
    qa: [
      { question: " why rust ", answer: " Because of safety. ", feature: "ai-answer", timestamp: START + 45000 },
      { question: "and why not", answer: "Because of the ecosystem.", feature: "follow-up", timestamp: START + 100000 },
      { question: "what now", answer: "Say nothing.", feature: "chat", timestamp: START + 45000 },
      { question: "what is on screen", answer: "A tree.", feature: "screen", timestamp: START + 30000 },
    ],
    mode: "interview",
  },
  {
    startedAt: START,
    companyName: "Sam",
    mode: "call",
    transcript: [{ at: START, text: "hello" }],
    qa: [{ question: "what now", answer: "Say nothing.", feature: "chat", timestamp: START }],
  },
  {
    startedAt: START,
    durationSeconds: 0,
    companyName: "  ",
    position: "\t",
    transcript: [{ at: START, text: "x" }],
    mode: "weird",
  },
  {
    startedAt: START,
    qa: [
      { question: "", answer: "", feature: "ai-answer", timestamp: START },
      { question: "q", answer: "a", feature: "ai-answer", timestamp: START },
    ],
  },
  {
    startedAt: START,
    transcript: [
      { at: START + 1000, text: "second" },
      { at: START, text: "first" },
      { at: START, text: "also first" },
    ],
  },
  {
    startedAt: 0,
    durationSeconds: 3725,
    transcript: [
      { at: -1000, text: "before" },
      { at: 0, text: "😀 emoji" },
    ],
    mode: "call",
  },
  {
    startedAt: 1767225599000,
    durationSeconds: 59.9,
    companyName: "Acme",
    position: "Engineer",
    transcript: [
      { at: 1767225599000, text: "last minute of the year" },
      { at: 1767225600000, text: "first minute of next year" },
    ],
  },
];

// --- The records. ----------------------------------------------------------
const lines = [];
const push = (record) => lines.push(JSON.stringify(record));

push({ k: "sessions", sessions: SESSIONS });
push({ k: "segments", sets: SEGMENT_SETS });

SESSIONS.forEach((session, index) => {
  push({ k: "hasResumeFacts", s: index, out: prompts.hasResumeFacts(session?.profile) });
  for (const [compact, personal] of OPTS) {
    const opts = { compact, personal };
    push({
      k: "resumeFacts",
      s: index,
      o: [compact, personal],
      out: prompts.buildResumeFacts(session, opts),
    });
    push({
      k: "sessionContext",
      s: index,
      o: [compact, personal],
      out: prompts.buildSessionContext(session, opts),
    });
  }
  push({ k: "screen", s: index, out: prompts.buildPrompt(session) });
  for (const text of LIVE_INPUTS) {
    push({ k: "live", s: index, in: text, out: prompts.buildLiveInterviewPrompt(text, session) });
    if (session === null || session.mode === "call") {
      push({ k: "liveCall", s: index, in: text, out: prompts.buildLiveCallPrompt(text, session) });
    }
  }
  for (const text of CHAT_INPUTS) {
    push({ k: "chat", s: index, in: text, out: prompts.buildChatPrompt(text, session) });
  }
  for (const text of FOLLOW_UP_INPUTS) {
    push({ k: "followUp", s: index, in: text, out: prompts.buildFollowUpPrompt(text, session) });
  }
});
for (const text of personalTexts) {
  push({ k: "personal", in: text, out: prompts.isPersonalQuestion(text) });
}
for (const text of TOKEN_TEXTS) {
  push({ k: "estimateTokens", in: text, out: prompts.estimateTokens(text) });
}

for (const text of WORD_TEXTS) push({ k: "countWords", in: text, out: notes.countWords(text) });
SEGMENT_SETS.forEach((segments, index) => {
  push({ k: "transcriptWords", g: index, out: notes.transcriptWordCount(segments) });
  push({ k: "wantsNotes", g: index, out: notes.wantsNotes(segments) });
  for (const max of TRANSCRIPT_LIMITS) {
    push({ k: "transcriptText", g: index, max, out: notes.transcriptText(segments, max) });
  }
});
for (const mode of ["interview", "call"]) {
  push({ k: "notesSections", mode, out: notes.notesSections(mode) });
  for (const text of NOTES_PROMPT_TEXTS) {
    push({ k: "notesPrompt", in: text, mode, out: notes.buildNotesPrompt(text, mode) });
  }
}
for (const raw of RAW_NOTES) push({ k: "cleanNotes", in: raw, out: notes.cleanNotes(raw) });

for (const at of TIMES) push({ k: "clockTime", at, out: exporter.clockTime(at) });
for (const seconds of DURATIONS) {
  const record = { k: "formatDuration" };
  if (seconds !== undefined) record.in = seconds;
  record.out = exporter.formatDuration(seconds);
  push(record);
}
for (const input of EXPORTS) {
  push({ k: "transcriptExport", input, out: exporter.buildTranscriptText(input) });
}
for (const at of [START, 1767225599000, 0, -1]) {
  for (const company of COMPANIES) {
    const record = { k: "transcriptFileName", at };
    if (company !== undefined) record.company = company;
    record.out = exporter.transcriptFileName(at, company);
    push(record);
  }
}

const output = `${lines.join("\n")}\n`;
rmSync(outDir, { recursive: true, force: true });

if (check) {
  // A checkout on Windows has carriage returns at the end of every line.
  const current = readFileSync(outFile, "utf8").replace(/\r\n/g, "\n");
  if (current !== output) {
    console.error("The prompts fixture is out of date. Run: node scripts/gen-prompts-fixture.mjs");
    process.exit(1);
  }
  console.log(`The prompts fixture is up to date (${lines.length} records).`);
} else {
  writeFileSync(outFile, output);
  console.log(`Wrote ${lines.length} records to ${outFile}`);
}
