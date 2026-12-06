// Local, zero-cost question detector.
//
// Decides whether what the interviewer just said is worth spending a model
// call on. Live speech-to-text has no punctuation and plenty of small talk, so
// the rules are deliberately loose about phrasing and strict about fillers.
//
//   detectQuestion(text) -> { isQuestion, confidence, reason }
//
// The manual Send shortcut (Ctrl+0) always asks, whatever this returns.

export interface QuestionVerdict {
  isQuestion: boolean;
  /** 0..1 — how sure the detector is. Only used for display and tuning. */
  confidence: number;
  /** A short machine-readable reason, handy in tests and the diagnostics log. */
  reason:
    | "empty"
    | "too-short"
    | "filler"
    | "question-mark"
    | "opener"
    | "opener+question-mark"
    | "task"
    | "task+question-mark"
    | "phrase"
    | "mentions-question"
    | "statement";
}

// Openers that introduce a real question or an interview prompt even without
// any punctuation. Multi-word entries are matched against the start of the
// text, single words against the first word.
const QUESTION_OPENERS = [
  "what", "whats", "what's", "why", "how", "when", "where", "which", "who", "whose", "whom",
  "tell me", "describe", "explain", "walk me through", "take me through", "talk me through",
  "can you", "could you", "would you", "will you", "have you", "do you", "did you", "are you",
  "were you", "is it", "is there", "are there", "is this", "do we", "have we", "should i",
  "should we", "lets talk", "let's talk", "please tell", "please describe", "please explain",
  "please share", "share with", "give me", "give an example", "tell us", "walk us through",
];

// Interview prompts that are instructions rather than questions ("write a
// function that…", "given a sorted array…"). They deserve an answer just as
// much, so they count — with a lower confidence than an explicit question.
const TASK_OPENERS = [
  "write", "implement", "solve", "code", "given", "find", "sort", "reverse", "optimize",
  "optimise", "debug", "fix", "design", "calculate", "compute", "compare", "difference between",
  "differences between", "pros and cons", "advantages", "disadvantages", "talk about",
  "start with", "suppose", "assume", "consider", "imagine", "you are given", "you have",
  "let us", "let's", "now", "next", "first", "define", "list", "identify", "refactor",
  "review", "test", "prove", "derive", "draw", "build", "create", "add", "remove", "convert",
  "merge", "split", "parse", "validate", "handle", "make", "take", "pick", "choose",
  "time complexity", "space complexity", "big o",
];

// Hindi / Hinglish openers, because code-switched interviews are common.
const HINGLISH_OPENERS = [
  "kya", "kyu", "kyun", "kyon", "kaise", "kaisa", "kaisi", "kab", "kahan", "kaun", "kitna",
  "kitni", "kitne", "batao", "bataiye", "batayein", "bata", "samjhao", "samjhaiye", "samjha",
  "aapne", "aap ka", "aap ki", "aapke", "tumne", "tumhara", "kya aap", "kya tum", "kya hum",
  "describe karo", "explain karo", "explain kar", "batao ki", "bataiye ki", "kaise karenge",
  "kaise karoge", "kya hoga", "kya hai", "kaun sa", "kaun si", "kaunse",
];

// Phrases that are questions wherever they appear, even with no punctuation.
const QUESTION_PHRASES = [
  /\bany questions\b/,
  /\bquestions? for (?:me|us)\b/,
  /\banything you (?:want|would like|like) to ask\b/,
  /\bwhat questions\b/,
];

// Whole utterances that are acknowledgements, not questions.
const FILLERS = [
  "ok", "okay", "right", "yeah", "yes", "yep", "yup", "sure", "thanks", "thank you", "thats all",
  "that's all", "got it", "hmm", "hm", "mm", "mhm", "alright", "all right", "cool", "nice",
  "great", "perfect", "i see", "makes sense", "no", "nope", "nah", "fine", "good", "okay good",
  "okay thanks", "right right", "yeah yeah", "sounds good", "understood", "noted",
  "okay right", "right okay", "yeah okay", "okay yeah", "yeah right", "right yeah",
  "acha", "achha", "accha", "theek hai", "thik hai", "theek", "haan", "ha", "ji", "sahi hai",
  "bilkul", "ok ji", "okay ji", "shukriya", "dhanyavaad", "bahut badhiya", "badhiya",
];

// Conversational lead-ins that carry no meaning ("so what makes you…",
// "okay so how would you…"). Stripped before the opener check so the real
// opener is seen.
const LEAD_INS = [
  "okay so", "ok so", "alright so", "right so", "yeah so", "so basically", "so like",
  "so yeah", "okay yeah", "yeah okay", "okay right", "right okay",
  "okay", "ok", "yeah", "yes", "right", "alright", "cool",
  "so", "well", "and", "but", "also", "then", "basically", "actually", "honestly",
  "um", "uh", "hmm", "like", "now then", "just",
];

function stripLeadIns(text: string): string {
  let out = text;
  for (let i = 0; i < 3; i++) {
    const next = LEAD_INS.find((lead) => out.startsWith(`${lead} `));
    if (!next) break;
    out = out.slice(next.length).trim();
  }
  return out;
}

function normalize(raw: string): string {
  return raw
    .toLowerCase()
    .replace(/[‘’“”]/g, "'")
    .replace(/[^\p{L}\p{N}'?\-\s]/gu, " ") // keep letters, digits, apostrophes, hyphens, ?
    .replace(/\s+/g, " ")
    .trim();
}

function startsWithAny(text: string, list: string[]): boolean {
  for (const phrase of list) {
    if (text === phrase) return true;
    if (text.startsWith(`${phrase} `)) return true;
    // "what's" / "let's" style entries may appear with the apostrophe stripped
    const bare = phrase.replace(/'/g, "");
    if (bare !== phrase && (text === bare || text.startsWith(`${bare} `))) return true;
  }
  return false;
}

/** True when the text contains the word "question" (as a word). */
function mentionsQuestion(text: string): boolean {
  return /\bquestions?\b/.test(text);
}

export function detectQuestion(raw: string): QuestionVerdict {
  const text = normalize(raw ?? "");
  if (!text) return { isQuestion: false, confidence: 0, reason: "empty" };

  const bare = text.replace(/[?\s]+$/g, "").trim();
  const hasQuestionMark = text.includes("?");
  // Tag questions carry no question mark in a live transcript: "…, right",
  // "…, is that okay". They are explicit questions all the same.
  // Tested on a comma-preserving copy: normalize() deliberately drops commas.
  const tagged = raw
    .toLowerCase()
    .replace(/[\u2018\u2019\u201c\u201d]/g, "'")
    .replace(/[.!?;\s]+$/g, "")
    .replace(/\s+/g, " ")
    .trim();
  const hasTag = /,\s*(?:right|correct|okay|ok|isn't it|isnt it|is that okay|is that right|does that make sense|don't you think|dont you think|yes|no)$/.test(tagged);
  const explicit = hasQuestionMark || hasTag;
  const words = bare.split(" ").filter(Boolean);

  // Acknowledgements never count, with or without a question mark.
  if (FILLERS.includes(bare)) return { isQuestion: false, confidence: 0.05, reason: "filler" };

  // A question mark is trusted down to two words ("any questions?"); without
  // one, a live-transcript fragment needs at least four words to be a question.
  const minWords = explicit ? 2 : 4;
  if (words.length < minWords) return { isQuestion: false, confidence: 0.15, reason: "too-short" };

  const core = stripLeadIns(bare);
  if (FILLERS.includes(core)) return { isQuestion: false, confidence: 0.05, reason: "filler" };
  const isOpener = startsWithAny(core, QUESTION_OPENERS) || startsWithAny(core, HINGLISH_OPENERS);
  const isTask = !isOpener && startsWithAny(core, TASK_OPENERS);

  if (isOpener) {
    return explicit
      ? { isQuestion: true, confidence: 0.99, reason: "opener+question-mark" }
      : { isQuestion: true, confidence: 0.85, reason: "opener" };
  }
  if (isTask) {
    return explicit
      ? { isQuestion: true, confidence: 0.9, reason: "task+question-mark" }
      : { isQuestion: true, confidence: 0.7, reason: "task" };
  }
  if (explicit) return { isQuestion: true, confidence: 0.95, reason: "question-mark" };

  if (QUESTION_PHRASES.some((re) => re.test(bare))) {
    return { isQuestion: true, confidence: 0.8, reason: "phrase" };
  }

  // "I have a question about the next round" is a statement about a question,
  // not a question — and the interviewer is the one who asks anyway.
  if (mentionsQuestion(bare)) return { isQuestion: false, confidence: 0.3, reason: "mentions-question" };

  return { isQuestion: false, confidence: 0.1, reason: "statement" };
}

/** Convenience wrapper for call sites that only need the boolean. */
export function isQuestion(raw: string): boolean {
  return detectQuestion(raw).isQuestion;
}
