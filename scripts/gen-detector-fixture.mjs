#!/usr/bin/env node
// Writes the fixture the Rust question detector is checked against.
//
// The TypeScript detector in src/lib/questionDetector.ts is the reference.
// This script runs it over a few thousand sentences - the ones in its own
// tests, every opener and word list it uses, and generated combinations - and
// writes what it decided to
// rust/crates/cloakiq-core/tests/fixtures/detector-parity.jsonl, one JSON
// object per line:
//
//   {"t":"how would you design a rate limiter","q":true,"s":0.92,"r":"wh-inversion","k":true}
//
//   t  the text          q  isQuestion        s  confidence
//   r  reason            k  complete
//   c  [afterAnswer, earlyInCall, confidence], left out for the plain context
//
// Run it again after changing the TypeScript detector, then run the Rust
// tests: `node scripts/gen-detector-fixture.mjs && (cd rust && cargo test)`.
//
//   node scripts/gen-detector-fixture.mjs            write the fixture
//   node scripts/gen-detector-fixture.mjs --check    fail if it is out of date
import { build } from "esbuild";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const detectorSource = readFileSync(join(root, "src/lib/questionDetector.ts"), "utf8");
const testSource = readFileSync(join(root, "tests/questionDetector.test.ts"), "utf8");
const outFile = join(root, "rust/crates/cloakiq-core/tests/fixtures/detector-parity.jsonl");
const check = process.argv.includes("--check");

// --- The reference detector, bundled so Node can import it. ---------------
const outDir = mkdtempSync(join(tmpdir(), "cloakiq-fixture-"));
const bundle = join(outDir, "detector.mjs");
await build({
  entryPoints: [join(root, "src/lib/questionDetector.ts")],
  outfile: bundle,
  bundle: true,
  platform: "node",
  format: "esm",
  target: "node20",
  logLevel: "warning",
});
const { detectQuestion } = await import(pathToFileURL(bundle).href);

// --- The word lists, read from the detector's own source. -----------------
function list(name) {
  const m = new RegExp(`const ${name}\\b[^=]*=\\s*(?:new Set\\()?\\[`).exec(detectorSource);
  if (!m) throw new Error(`no list ${name}`);
  // Walk to the bracket that closes the list, stepping over strings and comments.
  let depth = 1;
  let i = m.index + m[0].length;
  for (; i < detectorSource.length && depth > 0; i++) {
    const c = detectorSource[i];
    if (c === '"') {
      i = detectorSource.indexOf('"', i + 1);
    } else if (c === "/" && detectorSource[i + 1] === "/") {
      i = detectorSource.indexOf("\n", i);
    } else if (c === "[") {
      depth++;
    } else if (c === "]") {
      depth--;
    }
  }
  const body = detectorSource.slice(m.index + m[0].length, i - 1);
  return [...body.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((x) => x[1]);
}

const L = {
  aux: list("AUX"),
  subject: list("SUBJECT"),
  blocking: list("BLOCKING_SUBJECT"),
  wh: list("WH_WORDS"),
  whPatterns: list("WH_PATTERNS"),
  shortQuestions: list("SHORT_QUESTIONS"),
  openers: list("PROMPT_OPENERS"),
  tasks: list("TASK_OPENERS"),
  ambiguous: list("AMBIGUOUS_TASKS"),
  coding: list("CODING_WORDS"),
  hinglish: list("HINGLISH_OPENERS"),
  fillers: list("FILLERS"),
  leadIns: list("LEAD_INS"),
  smallTalk: list("SMALL_TALK"),
  smallTalkExact: list("SMALL_TALK_EXACT"),
  announcements: list("ANNOUNCEMENTS"),
  verbs: list("VERBS"),
  verbBases: list("SUBJECT_VERB_BASES"),
  temporal: list("TEMPORAL"),
  temporalVerbs: list("TEMPORAL_VERBS"),
};

// A small generator with a fixed seed, so the fixture is the same on every run.
let seed = 0x2f6e2b1;
function random() {
  seed ^= seed << 13;
  seed ^= seed >>> 17;
  seed ^= seed << 5;
  return ((seed >>> 0) % 1_000_000) / 1_000_000;
}
const pick = (items) => items[Math.floor(random() * items.length)];
const every = (items, step) => items.filter((_, i) => i % step === 0);

const sentences = new Set();
const add = (text) => {
  const trimmed = text.replace(/\s+/g, " ").trim();
  if (trimmed) sentences.add(trimmed);
};

// 1. Everything that looks like a sentence in the detector's own tests.
for (const m of testSource.matchAll(/"((?:[^"\\]|\\.)*)"/g)) {
  const s = m[1];
  if (s.includes(" ") || s.endsWith("?") || /[^\x00-\x7f]/.test(s)) add(s);
}

// 2. Every opener, with the endings that change the decision.
const TAILS = ["", "?", " the system", " your experience", " with microservices", " the database", " in java", ", right"];
const PREFIXES = ["", "so ", "okay ", "thanks. ", "i mean ", "and ", "well, ", "alright. "];
for (const name of ["openers", "tasks", "ambiguous", "hinglish", "smallTalk", "leadIns", "shortQuestions", "announcements", "whPatterns"]) {
  for (const entry of every(L[name], 2)) {
    add(entry);
    add(`${entry}?`);
    add(`${entry} the system`);
    add(`${entry} your experience with kubernetes`);
    add(`so ${entry} with microservices`);
    add(`thanks. ${entry} the database`);
    add(`${entry}, right`);
    add(`${entry} about the rate limiter, is that correct`);
  }
}
for (const entry of L.fillers) {
  add(entry);
  add(`${entry} so how would you design a chat system`);
  add(`how would you design a chat system ${entry}`);
}
for (const entry of L.smallTalkExact) {
  add(entry);
  add(`${entry}. how would you design a chat system`);
  add(`${entry} how would you design a chat system`);
}

// 3. Inverted and subject questions, with and without a question mark.
const VERBS = ["know", "like", "use", "handle", "build", "prefer", "design", "explain", "debug", "test"];
const NOUNS = ["system", "cache", "api", "team", "rate limiter", "database", "microservices", "query"];
const ADVERBS = ["", " really", " usually", " always", " now"];
for (const aux of every(L.aux, 2)) {
  for (const subject of every(L.subject, 4)) {
    for (let i = 0; i < 2; i++) {
      const core = `${aux} ${subject}${pick(ADVERBS)} ${pick(VERBS)} the ${pick(NOUNS)}`;
      add(core);
      add(`${core}?`);
      add(`${pick(PREFIXES)}${core}`);
    }
  }
}
for (const wh of [...L.wh, "what's", "who's", "where's", "how's", "why'd", "what'll"]) {
  for (let i = 0; i < 8; i++) {
    const aux = pick(L.aux);
    const subject = pick(L.subject);
    const verb = pick(VERBS);
    const noun = pick(NOUNS);
    add(`${wh} ${aux} ${subject} ${verb} the ${noun}`);
    add(`${wh} ${aux} ${subject} ${verb} the ${noun}?`);
    add(`${wh} ${verb} the ${noun}`);
    add(`${wh} ${verb} the ${noun}?`);
    add(`${wh} ${noun} ${verb} the ${pick(NOUNS)}`);
    add(`${wh} ${subject} ${verb} the ${noun}`);
    add(`${wh} the ${noun} ${verb} the ${pick(NOUNS)}`);
    add(`${pick(PREFIXES)}${wh} ${aux} ${subject} ${verb} the ${noun}`);
    add(`${wh} ${pick(L.blocking)} ${verb} the ${noun}`);
    add(`${wh} ${pick(L.verbBases)} the ${noun}`);
    add(`${wh} ${pick(L.verbBases)} ${pick(["you", "me", "it", "them", "the team"])}`);
    add(`${wh} ${pick(L.verbBases)} ${pick(L.aux)} the ${noun}`);
    add(`${wh} ${pick(L.verbBases)} ${pick(L.blocking)} ${verb}`);
  }
  for (const pattern of every(L.whPatterns, 2)) {
    add(`${wh} ${pattern.slice(wh.length + 1)} the ${pick(NOUNS)}`);
  }
}

// 4. Tasks that only count because a coding word follows.
for (const task of L.ambiguous) {
  for (let i = 0; i < 3; i++) {
    const coding = pick(L.coding);
    add(`${task} ${coding}`);
    add(`${task} a ${coding}`);
    add(`${task} the ${coding} in this code`);
    add(`${task} ${pick(VERBS)} the ${pick(NOUNS)}`);
    add(`${task} i ${pick(VERBS)} the ${pick(NOUNS)}`);
    add(`${task} we ${pick(VERBS)} the ${pick(NOUNS)}`);
  }
}
for (const word of every(L.coding, 3)) {
  add(`write a function for ${word}`);
  add(`now ${word} in place`);
  add(`the ${word} is fine`);
  add(`how do you handle ${word}`);
}

// 5. Statements, fragments and the tags that turn them into questions.
const STATEMENTS = [
  "we deployed the service last week",
  "i worked on the payments team for three years",
  "the database was slow so we added a cache",
  "our team uses kubernetes and docker",
  "i have experience with react and node",
  "it was a challenging project but we delivered",
  "first i built the api and then the ui",
  "the interviewer is going to ask about system design",
  "there is a memory leak in this code",
  "the time complexity is o(n)",
  "the time complexity is o(n), is that right",
  "the time complexity is o(n), right",
  "that covers the basics, right",
  "you worked at infosys, correct",
  "i think we are done here, okay",
  "does that make sense, okay",
  "we use postgres, is that clear",
  "the cache is invalid, don't you think",
  "so the answer is no, true",
  "let me share my screen",
  "i will ask you a question",
  "i want to ask",
  "i want to ask you",
  "i want to ask you about",
  "let me ask you about your team",
  "can i ask you how you handle it",
  "i'd like to ask what you would do",
  "may i ask whether you agree",
  "let me ask you something",
  "how would you design a",
  "how would you design",
  "what is the",
  "what is the difference",
  "what is the difference between a process and",
  "the difference between a process and",
  "is there",
  "is it",
  "can you",
  "how to",
  "how to reverse a linked list",
  "how many",
  "how many requests per second",
  "what about",
  "what about the database",
  "so what",
  "then what",
  "why not",
  "how so",
  "tell me more",
  "describe yourself",
  "an example",
  "like what",
  "anything else",
  "any questions",
  "any other questions",
  "any questions for me",
  "do you have any questions",
  "do you have questions",
  "questions for us",
  "anything else you want to add",
  "anything else to ask",
  "anything else we need to know",
  "is there anything you would like to ask",
  "what would you like to ask",
  "do you want to ask anything",
  "any doubts",
  "any queries",
  "koi question",
  "koi sawaal hai",
  "sawaal hai",
  "what questions do you have",
  "i have a question",
  "that is a good question",
  "the question is about scaling",
  "we asked the question yesterday",
  "is that okay",
  "does that make sense",
  "is that okay?",
  "okay",
  "ok",
  "yeah",
  "no",
  "yes",
  "true",
  "uh",
  "um",
  "hmm",
  "right",
  "thanks",
  "okay thanks",
  "alright, noted",
  "good morning",
  "hello",
  "hi there",
  "how are you",
  "i am fine",
  "nice to meet you",
  "can you hear me",
  "yes i can hear you",
  "one second",
  "give me a moment",
  "let me think",
  "i see",
  "got it",
  "makes sense",
  "sounds good",
  "perfect",
  "great",
  "cool",
  "sure",
  "of course",
  "exactly",
  "i agree",
  "that is right",
  "you are right",
  "thank you so much",
  "thanks a lot",
  "have a good day",
  "bye",
  "see you",
  "talk to you later",
  "i need to go",
  "let us begin",
  "let us start",
  "we can start",
  "are you ready",
  "i am ready",
  "ready when you are",
  "go ahead",
  "please continue",
  "take your time",
  "no rush",
  "sorry about that",
  "my bad",
  "i apologize",
  "no problem",
  "no worries",
  "all good",
  "you are muted",
  "you are breaking up",
  "the audio is not clear",
  "can you repeat that",
  "could you say that again",
  "i did not catch that",
  "i missed that",
  "what was the question",
  "sorry, what",
  "pardon",
  "excuse me",
  "one more thing",
  "also",
  "by the way",
  "actually",
  "basically",
  "to be honest",
  "i think",
  "i believe",
  "in my opinion",
  "from my experience",
  "as i said",
  "like i mentioned",
  "moving on",
  "next question",
  "next",
  "alright",
  "okay then",
  "so yeah",
  "well",
  "anyway",
  "hmm okay",
  "uh huh",
  "mm hmm",
  "yeah yeah",
  "okay okay",
  "right right",
  "so so",
  "good good",
  "nice",
  "awesome",
  "excellent",
  "fantastic",
  "wonderful",
  "lovely",
  "brilliant",
  "super",
  "fine",
  "okay fine",
  "that is fine",
  "that works",
  "works for me",
  "i am good",
  "i am okay",
  "i am done",
  "i am finished",
  "that is all",
  "that is it",
  "nothing else",
  "no more",
  "we are done",
  "we are finished",
  "time is up",
  "we are out of time",
  "let us wrap up",
  "i have to go now",
  "see you next time",
  "bye bye",
  "good night",
  "good evening",
  "good afternoon",
  "how is it going",
  "how is your day",
  "how is your day going",
  "how are you doing",
  "how are you today",
  "how is everything",
  "how is your week",
  "how is your week going",
  "how is the weather",
  "how is the weather there",
  "where are you",
  "where are you located",
  "where are you calling from",
  "i am in india",
  "i am in bangalore",
  "i am working from home",
  "i am in the office",
  "the office is in",
  "i joined last year",
  "i joined in 2021",
  "i have been working",
  "i have been working here",
  "i have been working here for two years",
  "it has been a while",
  "it has been a long time",
  "long time no see",
  "how have you been",
  "how has your week been",
  "how was your weekend",
  "how was your day",
  "what did you do",
  "what did you do today",
  "what are you working on",
  "what are you doing",
  "what do you do",
  "what is your role",
  "what is your job",
  "what is your title",
  "what is your experience",
  "what is your background",
  "what is your education",
  "what is your degree",
  "what is your college",
  "what is your university",
  "what is your location",
  "what is your notice period",
  "what is your current ctc",
  "what is your expected ctc",
  "what is your salary",
  "what is your package",
  "what is your age",
  "what is your date of birth",
  "what is your birthday",
  "what is your name",
  "what is your email",
  "what is your phone number",
  "what is your address",
  "what is your linkedin",
  "what is your github",
  "what is your portfolio",
  "what is your website",
  "what is your resume",
  "what is your cv",
  "what is your strength",
  "what is your weakness",
  "what are your strengths",
  "what are your weaknesses",
  "what are your hobbies",
  "what are your interests",
  "what are your goals",
  "what are your future plans",
  "what are you looking for",
  "what are you passionate about",
  "what motivates you",
  "what excites you",
  "what do you like about this company",
  "what do you know about us",
  "what do you know about our company",
  "what do you know about our product",
  "why do you want this job",
  "why do you want to join us",
  "why are you leaving",
  "why are you looking for a change",
  "why should we hire you",
  "why did you apply",
  "why did you choose this role",
  "why did you leave your last job",
  "why did you quit",
  "why are you interested in this role",
  "why are you interested in this position",
  "why are you interested in our company",
  "why are you a good fit",
  "why should we select you",
  "why do you think you are suitable",
  "how did you hear about us",
  "how did you find this job",
  "how did you get into coding",
  "how did you learn react",
  "how did you prepare for this interview",
  "how do you handle pressure",
  "how do you handle stress",
  "how do you handle conflict",
  "how do you handle feedback",
  "how do you handle criticism",
  "how do you handle deadlines",
  "how do you prioritize your work",
  "how do you manage your time",
  "how do you work in a team",
  "how do you keep yourself updated",
  "how do you learn new things",
  "how do you debug",
  "how do you test",
  "how do you deploy",
  "how do you handle production issues",
  "how do you handle a difficult client",
  "how do you handle a memory leak",
  "how do you handle a slow query",
  "how do you handle a deadlock",
  "how do you handle a race condition",
  "how do you handle a failed deployment",
  "how do you handle a rollback",
  "how do you handle a security issue",
  "how do you handle a performance issue",
  "how do you handle a legacy codebase",
  "how do you handle technical debt",
  "how do you handle code reviews",
  "how do you handle a remote team",
  "how do you handle time zones",
  "how do you handle a complex problem",
  "how do you handle a startup",
  "how do you handle a fast paced environment",
  "how do you handle a salary negotiation",
  "how do you handle a job offer",
  "how do you handle a system design interview",
  "how do you handle a live coding session",
  "how do you handle a migration",
  "how do you handle an incident",
  "how do you handle a failover",
  "how do you handle a cache invalidation",
  "how do you handle a rate limit",
  "how do you handle a retry",
  "how do you handle a timeout",
  "how do you handle a queue",
  "how do you handle a webhook",
  "how do you handle a background job",
  "how do you handle a distributed system",
  "how do you handle a ci cd pipeline",
  "how do you handle a flaky test",
  "how do you handle a vulnerability",
  "how do you handle an api key",
  "how do you handle authentication",
  "how do you handle encryption",
  "how do you handle a cors issue",
  "how do you handle an sql injection",
  "how do you handle a data leak",
  "how do you handle gdpr",
  "how do you handle a unicode issue",
  "how do you handle a responsive design",
  "how do you handle a mobile app",
  "how do you handle a web app",
  "how do you handle a desktop app",
  "how do you handle a cli tool",
  "how do you handle a library",
  "how do you handle a framework",
  "how do you handle a debugger",
  "how do you handle a logger",
  "how do you handle a dashboard",
  "how do you handle a feature flag",
  "how do you handle a canary release",
  "how do you handle a database shard",
  "how do you handle a read replica",
  "how do you handle eventual consistency",
  "how do you handle a network split",
  "how do you handle an out of memory error",
  "how do you handle a null pointer",
  "how do you handle a merge conflict",
  "how do you handle a pull request",
  "how do you handle a monorepo",
  "how do you handle a json file",
  "how do you handle a pdf file",
  "how do you handle a zip file",
  "how do you handle a temporary file",
  "how do you handle a password reset",
  "how do you handle a two factor authentication",
  "how do you handle a jwt",
  "how do you handle a session cookie",
  "how do you handle a content security policy",
  "how do you handle a certificate expiry",
  "how do you handle a dns record",
  "how do you handle a reverse proxy",
  "how do you handle a cdn",
  "how do you handle an etag",
  "how do you handle a keep alive connection",
  "how do you handle a tcp handshake",
  "how do you handle an http2 stream",
  "how do you handle a websocket connection",
  "how do you handle a server sent event",
  "how do you handle an idempotency key",
  "how do you handle a user agent",
  "how do you handle a rate limit header",
  "how do you handle a retry after header",
  "how do you handle a location header",
  "how do you handle a service worker",
  "how do you handle a web worker",
  "how do you handle a broadcast channel",
  "how do you handle a wasm module",
  "how do you handle a webgl context",
  "how do you handle a canvas element",
  "how do you handle a template literal",
  "how do you handle a proxy object",
  "how do you handle a generator",
  "how do you handle a promise",
  "how do you handle a callback",
  "how do you handle a closure",
  "how do you handle a module",
  "how do you handle a decorator",
  "how do you handle a mixin",
  "how do you handle an interface",
  "how do you handle a constant",
  "how do you handle a variable",
  "how do you handle a let binding",
  "how do you handle a hoisting",
  "how do you handle a prototype chain",
  "how do you handle a this binding",
  "how do you handle a new keyword",
  "how do you handle a typeof operator",
  "how do you handle a ternary operator",
  "how do you handle a spread operator",
  "how do you handle a default parameter",
  "how do you handle an optional chaining",
  "how do you handle a nullish coalescing",
  "how do you handle a for loop",
  "how do you handle a while loop",
  "how do you handle a labeled statement",
  "how do you handle a break statement",
  "how do you handle a try catch block",
  "how do you handle a switch statement",
  "how do you handle an if statement",
  "how do you handle an expression statement",
  "how do you handle an eval call",
  "how do you handle a set timeout",
  "how do you handle an event emitter",
  "how do you handle a readable stream",
  "how do you handle a buffer",
  "how do you handle a crypto module",
  "how do you handle an http module",
  "how do you handle a net module",
  "how do you handle a child process",
  "how do you handle a worker thread",
  "how do you handle a file system",
  "how do you handle a path module",
  "how do you handle a url module",
  "how do you handle an assert module",
  "how do you handle a fetch call",
  "how do you handle a websocket client",
  "how do you handle a graphql client",
  "how do you handle a rest client",
  "how do you handle a throttle function",
  "how do you handle a debounce function",
  "how do you handle a deep clone",
  "how do you handle a reducer",
  "how do you handle a middleware",
  "how do you handle an interceptor",
  "how do you handle a resolver",
  "how do you handle a plugin",
  "how do you handle a source map",
  "how do you handle a bundle split",
  "how do you handle a tree shake",
  "how do you handle a minification",
  "how do you handle a code split",
  "how do you handle a lazy load",
  "how do you handle a preload",
  "how do you handle a subresource integrity",
  "how do you handle a document domain",
  "how do you handle a history api",
  "how do you handle a view transition",
  "how do you handle a dialog element",
  "how do you handle a details element",
  "how do you handle a picture element",
  "how do you handle a table element",
  "how do you handle a label element",
  "how do you handle a form element",
  "how do you handle a button element",
  "how do you handle an input element",
  "how do you handle a blockquote element",
  "how do you handle a code element",
  "how do you handle a pre element",
  "how do you handle a strong element",
  "how do you handle an abbr element",
  "how do you handle a br element",
];
for (const s of STATEMENTS) {
  add(s);
  add(`${s}?`);
  add(`${s}.`);
}

// 6. Other languages.
const OTHER = [
  "¿cómo funciona el garbage collector?",
  "cómo harías un rate limiter",
  "qué opinas de kubernetes",
  "cuéntame sobre tu experiencia",
  "puedes explicar el índice de la base de datos",
  "qu'est-ce que tu as fait",
  "comment ça marche",
  "explique-moi la différence entre rest et graphql",
  "peux-tu décrire ton projet",
  "warum hast du das gemacht",
  "wie funktioniert das",
  "erkläre mir den unterschied",
  "o que você faria",
  "como funciona o cache",
  "explique como você resolveu",
  "che cosa faresti",
  "come funziona",
  "spiegami la differenza",
  "wat is het verschil",
  "hoe werkt het",
  "leg uit hoe je dat doet",
  "что такое индекс",
  "как работает кэш",
  "расскажи о своем опыте",
  "co to jest",
  "jak to działa",
  "opisz swoje doświadczenie",
  "neden böyle yaptın",
  "nasıl çalışıyor",
  "bu kodda ne var",
  "anlatır mısın",
  "söyleyebilir misin",
  "为什么选择这个方案",
  "怎么优化这个查询",
  "什么时候用缓存",
  "有没有更好的办法",
  "你用过微服务吗",
  "介绍一下你的项目",
  "寫一個函數",
  "なぜそう思った",
  "どう実装しますか",
  "什么时候ですか",
  "説明してください",
  "解いてください",
  "왜 그렇게 생각해",
  "어떻게 구현해",
  "설명해 주세요",
  "이것이 맞나요",
  "kya aapne kabhi microservices use kiya hai",
  "aapne kaun ka project banaya hai",
  "bataiye ki aapka experience kaisa raha",
  "kaise karenge isko optimize",
  "kitna experience hai aapko react mein",
  "koi sawaal",
  "kuch poochna hai",
  "aap kya sochte ho",
  "kitna package milega",
  "notice period kya hai",
  "tell me about your experience, kya lagta hai",
];
for (const s of OTHER) {
  add(s);
  add(s.replace(/[?!.]+$/, ""));
  add(`${s} the system`);
  add(`so ${s}`);
}

// 7. Punctuation, quotes, dashes and anything a speech engine might produce.
const SHAPES = [
  "how would you design a rate limiter",
  "what's the difference between a process and a thread",
  "what’s the difference between a process and a thread",
  "what`s the difference",
  "what is the difference - and why does it matter",
  "what is the difference — and why does it matter",
  "what is the difference – and why does it matter",
  "how do you handle it: retries, backoff and timeouts",
  "how do you handle it; retries and timeouts",
  "how do you handle it, retries and timeouts",
  "how do you handle it and timeouts",
  "how do you handle it but not timeouts",
  "how do you handle it or timeouts",
  "how do you handle it plus timeouts",
  "how do you handle it however timeouts",
  "how do you handle it whereas timeouts",
  "how do you handle it although timeouts",
  "how do you handle it though timeouts",
  "how do you handle it since timeouts",
  "how do you handle it while timeouts",
  "how do you handle it because timeouts",
  "how do you handle it also timeouts",
  "how do you handle it then timeouts",
  "how do you handle it so timeouts",
  "how do you handle it and or timeouts",
  "how do you handle it, and what about timeouts",
  "the cache is warm, right, and the db is slow",
  "the cache is warm, right; how do you fix it",
  "is it o(n)? yes",
  "is it o(n)? no",
  "is it o(n); no",
  "is it o(n)! no",
  "is it o(n)... no",
  "wait. how do you handle it",
  "wait.. how do you handle it",
  "wait... how do you handle it",
  "hmm. so. how do you handle it",
  "so, um, how do you handle it",
  "how do you handle it (in production)",
  "how do you handle it [in production]",
  "how do you handle it / in production",
  "how do you handle it @ scale",
  "how do you handle it #1",
  "how do you handle it 100%",
  "how do you handle it in 2024",
  "how do you handle 1000 requests per second",
  "how do you handle 3.5 million requests",
  "is 2 + 2 = 4",
  "what is 2 + 2",
  "   how do you handle it   ",
  "\thow do you handle it\t",
  "how do you handle it\n",
  "how\u00a0do you handle it",
  "HOW DO YOU HANDLE IT",
  "How Do You Handle It",
  "hOw dO yOu hAnDlE iT",
  "how do you handle it???",
  "how do you handle it??",
  "how do you handle it ?",
  "how do you handle it ? ",
  "how do you handle it,right",
  "how do you handle it , right",
  "how do you handle it ,right",
  "how do you handle it,  right",
  "how do you handle it, right?",
  "how do you handle it, okay?",
  "how do you handle it, ok",
  "how do you handle it, yes",
  "how do you handle it, no",
  "how do you handle it, yeah",
  "how do you handle it, true",
  "how do you handle it, correct",
  "how do you handle it, isn't it",
  "how do you handle it, isnt it",
  "how do you handle it, is that right",
  "how do you handle it, is that correct",
  "how do you handle it, is that clear",
  "how do you handle it, don't you think",
  "how do you handle it, dont you think",
  "how do you handle it, am i right",
  "how do you handle it, isn't that right",
  "how do you handle it, isnt that right",
  "how do you handle it, is that okay",
  "how do you handle it, does that make sense",
  "how do you handle it, right now",
  "how do you handle it, right away",
  "how do you handle it, ok then",
  "how do you handle it, okay then",
  "how do you handle it, no wait",
  "how do you handle it, yes but",
  "how do you handle it, true or false",
  "how do you handle it, correct me if i am wrong",
  "how do you handle it, right or wrong",
  "how do you handle it, is that right or wrong",
  "how do you handle it, right, is that correct",
  "how do you handle it, right, okay",
  "how do you handle it, okay, right",
  "how do you handle it, ok, is that okay",
  "how do you handle it, okay?",
  "how do you handle it, right.",
  "how do you handle it, right!",
  "how do you handle it, right;",
  "how do you handle it, right, how",
  "how do you handle it, right, so",
  "how do you handle it, right and then",
  "how do you handle it, right but",
  "how do you handle it, right or",
  "how do you handle it, right - how",
  "how do you handle it, right : how",
  "how do you handle it, right\t",
  "how do you handle it, right  ",
  "how do you handle it, right, right",
  "how do you handle it, right, no",
  "how do you handle it, no, right",
  "how do you handle it, yes, right",
  "how do you handle it, right, yes",
  "how do you handle it, right, true",
  "how do you handle it, true, right",
  "how do you handle it, right, isn't it",
  "how do you handle it, isn't it, right",
  "how do you handle it, okay, okay",
  "how do you handle it, okay, is that okay",
  "how do you handle it, is that okay, okay",
  "how do you handle it, okay, does that make sense",
  "how do you handle it, does that make sense, okay",
  "how do you handle it, ok, ok",
  "how do you handle it, ok, okay",
  "how do you handle it, okay, ok",
  "how do you handle it, okay, yes",
  "how do you handle it, yes, okay",
  "how do you handle it, okay, no",
  "how do you handle it, no, okay",
  "how do you handle it, okay, yeah",
  "how do you handle it, yeah, okay",
  "how do you handle it, okay, true",
  "how do you handle it, true, okay",
  "how do you handle it, okay, correct",
  "how do you handle it, correct, okay",
  "how do you handle it, okay, is that clear",
  "how do you handle it, is that clear, okay",
  "how do you handle it, okay, don't you think",
  "how do you handle it, don't you think, okay",
  "how do you handle it, okay, am i right",
  "how do you handle it, am i right, okay",
  "how do you handle it, okay, right",
  "how do you handle it, right, okay, right",
  "how do you handle it, right, okay, okay",
  "how do you handle it, okay, right, okay",
  "how do you handle it, okay, okay, right",
  "how do you handle it, right, right, right",
  "how do you handle it, okay, okay, okay",
  "how do you handle it, right, okay, yes",
  "how do you handle it, okay, right, no",
  "how do you handle it, no, right, okay",
  "how do you handle it, yes, okay, right",
  "how do you handle it, true, right, okay",
  "how do you handle it, right, true, okay",
  "how do you handle it, okay, true, right",
  "how do you handle it, is that okay, right",
  "how do you handle it, right, is that okay",
  "how do you handle it, does that make sense, right",
  "how do you handle it, right, does that make sense",
  "how do you handle it, is that clear, right",
  "how do you handle it, right, is that clear",
  "how do you handle it, is that correct, right",
  "how do you handle it, right, is that correct",
  "how do you handle it, is that right, right",
  "how do you handle it, right, is that right",
  "how do you handle it, isn't that right, right",
  "how do you handle it, right, isn't that right",
  "how do you handle it, isnt that right, right",
  "how do you handle it, right, isnt that right",
  "how do you handle it, dont you think, right",
  "how do you handle it, right, dont you think",
  "how do you handle it, am i right, right",
  "how do you handle it, right, am i right",
  "how do you handle it, isn't it, right",
  "how do you handle it, right, isn't it",
  "how do you handle it, isnt it, right",
  "how do you handle it, right, isnt it",
  "how do you handle it, correct, right",
  "how do you handle it, right, correct",
  "how do you handle it, yeah, right",
  "how do you handle it, right, yeah",
  "how do you handle it, no, right",
  "how do you handle it, right, no",
  "how do you handle it, yes, right",
  "how do you handle it, right, yes",
  "how do you handle it, true, right",
  "how do you handle it, right, true",
  "how do you handle it, ok, right",
  "how do you handle it, right, ok",
  "how do you handle it, okay, right?",
  "how do you handle it, right, okay?",
  "how do you handle it, okay? right",
  "how do you handle it, right? okay",
  "how do you handle it, right? right",
  "how do you handle it, okay? okay",
  "how do you handle it, right? is that okay",
  "how do you handle it, is that okay? right",
  "how do you handle it, okay? is that right",
  "how do you handle it, is that right? okay",
  "how do you handle it, right? is that correct",
  "how do you handle it, is that correct? right",
  "how do you handle it, right? am i right",
  "how do you handle it, am i right? right",
  "how do you handle it, right? isn't it",
  "how do you handle it, isn't it? right",
  "how do you handle it, right? don't you think",
  "how do you handle it, don't you think? right",
  "how do you handle it, right? true",
  "how do you handle it, true? right",
  "how do you handle it, right? yes",
  "how do you handle it, yes? right",
  "how do you handle it, right? no",
  "how do you handle it, no? right",
  "how do you handle it, right? yeah",
  "how do you handle it, yeah? right",
  "how do you handle it, right? okay, right",
  "how do you handle it, okay, right? right",
  "how do you handle it, right, okay? okay",
  "how do you handle it, okay? right, okay",
  "how do you handle it, right? right, right",
  "how do you handle it, right, right? right",
  "how do you handle it, okay? okay, okay",
  "how do you handle it, okay, okay? okay",
];
for (const s of SHAPES) add(s);

// 8. Noise: random word salad, so nothing is only tested on tidy sentences.
const VOCAB = [
  "the", "a", "system", "cache", "api", "you", "i", "we", "they", "is", "are", "do", "does", "can",
  "how", "what", "why", "when", "where", "who", "which", "design", "build", "handle", "explain",
  "write", "implement", "solve", "now", "then", "first", "next", "given", "function", "array",
  "linked", "list", "tree", "graph", "sql", "query", "docker", "kubernetes", "team", "project",
  "experience", "your", "my", "our", "their", "this", "that", "it", "them", "me", "us", "right",
  "okay", "so", "and", "but", "or", "because", "while", "however", "also", "plus", "not", "no",
  "yes", "true", "false", "o(n)", "n", "k", "2", "100", "3.5", "2024", "c++", "c#", "node.js",
  "react.js", "e-mail", "co-op", "re-try", "it's", "don't", "what's", "who's", "let's", "i'd",
  "you're", "we've", "they'll", "can't", "won't", "isn't", "aren't", "doesn't", "didn't",
];
for (let i = 0; i < 1000; i++) {
  const n = 1 + Math.floor(random() * 9);
  const words = [];
  for (let j = 0; j < n; j++) words.push(pick(VOCAB));
  const text = words.join(" ");
  add(text);
  add(`${text}?`);
  if (i % 3 === 0) add(`${text}, right`);
  if (i % 5 === 0) add(`${text}. ${pick(VOCAB)} ${pick(VOCAB)} ${pick(VOCAB)} ${pick(VOCAB)}?`);
  if (i % 7 === 0) add(`${text} - ${pick(VOCAB)} ${pick(VOCAB)} ${pick(VOCAB)}`);
}

// 9. The empty and near-empty inputs.
for (const s of ["", " ", "?", "??", " ? ", ".", "...", "!", ";", ",", "-", "—", "'", "\"", "`", "a", "I", "  a  "]) add(s);

// --- Run the reference detector over the corpus. ----------------------------
const CONTEXTS = [
  [false, false, null],
  [true, false, null],
  [false, true, null],
  [false, false, 0.4],
  [true, false, 0.9],
  [true, true, 0.5],
];

const lines = [];
const texts = [...sentences];
texts.forEach((text, index) => {
  // The plain context for every sentence, and a second one for every third.
  const chosen = [CONTEXTS[0]];
  if (index % 3 === 0) chosen.push(CONTEXTS[1 + Math.floor(random() * (CONTEXTS.length - 1))]);
  for (const [afterAnswer, earlyInCall, confidence] of chosen) {
    const context = { afterAnswer, earlyInCall };
    if (confidence !== null) context.confidence = confidence;
    const v = detectQuestion(text, context);
    const record = { t: text, q: v.isQuestion, s: v.confidence, r: v.reason, k: v.complete };
    if (afterAnswer || earlyInCall || confidence !== null) record.c = [afterAnswer, earlyInCall, confidence];
    lines.push(JSON.stringify(record));
  }
});
const output = `${lines.join("\n")}\n`;
rmSync(outDir, { recursive: true, force: true });

if (check) {
  // A checkout on Windows has carriage returns at the end of every line.
  const current = readFileSync(outFile, "utf8").replace(/\r\n/g, "\n");
  if (current !== output) {
    console.error("The detector fixture is out of date. Run: node scripts/gen-detector-fixture.mjs");
    process.exit(1);
  }
  console.log(`The detector fixture is up to date (${lines.length} verdicts).`);
} else {
  writeFileSync(outFile, output);
  console.log(`Wrote ${lines.length} verdicts for ${texts.length} sentences to ${outFile}`);
}
