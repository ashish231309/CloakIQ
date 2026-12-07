import type { CandidateProfile, InterviewSession } from "../store/useStore";
import { PROFILE_LIMITS } from "./resume/limits";

// ───────────────────────── candidate resume facts ─────────────────────────
//
// The candidate's profile (typed by hand or filled from an uploaded resume) reaches the model through ONE
// compact "CANDIDATE RESUME FACTS" block that every answer path shares:
//   live transcript      -> buildLiveInterviewPrompt  (via buildSessionContext)
//   screen analysis      -> buildPrompt               (via buildSessionContext)
//   chat tab             -> buildChatPrompt           (Home.tsx must call it - see its doc comment)
//   follow-up question   -> buildFollowUpPrompt       (ditto)
// The block is included whenever a profile exists - not only when the question *sounds* personal - because
// questions like "have you used Redis?" or "why this role?" are easy to mis-classify, and a technical answer
// is better when it can point at a real project. isPersonalQuestion() only decides how hard the prompt leans
// on the facts. Field sizes come from resume/limits.ts, the same limits the resume importer clamps to, so an
// imported profile is never silently cut off here. Email and phone are deliberately NOT sent: answering
// never needs them.

const FACTS_HEADER = "CANDIDATE RESUME FACTS";

/** Collapses whitespace and cuts at a line/word boundary, never mid-word. */
function squeeze(raw: string | undefined, max: number): string {
  const t = (raw ?? "")
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t\f\v ]+/g, " ")
    .replace(/ ?\n ?/g, "\n")
    .replace(/\n{2,}/g, "\n")
    .trim();
  if (t.length <= max) return t;
  const head = t.slice(0, max);
  const nl = head.lastIndexOf("\n");
  const sp = head.lastIndexOf(" ");
  const at = nl > max * 0.6 ? nl : sp > max * 0.6 ? sp : max;
  return head.slice(0, at).trimEnd() + "…";
}

/** Roughly how many tokens a string is (about four characters per token). */
export function estimateTokens(text: string): number {
  return Math.ceil((text ?? "").length / 4);
}

export interface ContextOptions {
  /**
   * The latency-critical live path: tighter caps on the job description
   * and the resume facts, and contact-style fields left out. Screen Analysis,
   * Chat and follow-ups keep the full context, where depth matters more than
   * the first word.
   */
  compact?: boolean;
  /**
   * The question is about the candidate personally. On the compact path this
   * decides how much of the facts is sent: a technical question gets the
   * working facts (summary, skills, experience, projects) and a one-line rule;
   * a personal one gets every compact field and the personal rule.
   */
  personal?: boolean;
}

// Caps for the compact (live) path. A spoken answer never needs the full
// resume: these hold the facts that actually come up in an interview and keep
// the whole live prompt inside ~1,200 tokens. 0 = field left out.
const COMPACT_LIMITS: Record<keyof typeof PROFILE_LIMITS, number> = {
  fullName: 80,
  email: 0,
  phone: 0,
  location: 0,
  summary: 220,
  skills: 200,
  experience: 450,
  projects: 450,
  education: 150,
  certifications: 120,
  linkedin: 0,
  github: 0,
};
// On the compact path a technical question does not need the candidate's name,
// education or certifications — only a personal question can ask about them.
const TECHNICAL_FIELDS = new Set(["summary", "skills", "experience", "projects"]);
const COMPACT_DESCRIPTION_CHARS = 350;

/** True when the profile has any content a model could actually use (contact details alone do not count). */
export function hasResumeFacts(p: CandidateProfile | null | undefined): p is CandidateProfile {
  return !!p && [p.fullName, p.summary, p.skills, p.experience, p.projects, p.education, p.certifications]
    .some((v) => typeof v === "string" && v.trim().length > 0);
}

/** The "CANDIDATE RESUME FACTS" block ("" when the session has no usable profile). */
export function buildResumeFacts(session: InterviewSession | null | undefined, opts: ContextOptions = {}): string {
  // A regular call never carries the candidate's resume facts.
  if (session?.mode === "call") return "";
  const p = session?.profile;
  if (!hasResumeFacts(p)) return "";
  const full = PROFILE_LIMITS;
  const limit = (field: keyof typeof PROFILE_LIMITS) => (opts.compact ? COMPACT_LIMITS[field] : full[field]);
  const skip = (field: keyof typeof PROFILE_LIMITS) =>
    opts.compact && (COMPACT_LIMITS[field] === 0 || (!opts.personal && !TECHNICAL_FIELDS.has(field)));
  const lines: string[] = [
    opts.compact
      ? `${FACTS_HEADER}:`
      : `${FACTS_HEADER} (the candidate's real background - the ONLY source for claims about their own past):`,
  ];
  const add = (label: string, value: string | undefined, max: number, field: keyof typeof PROFILE_LIMITS) => {
    if (skip(field)) return;
    const v = squeeze(value, max);
    if (!v) return;
    lines.push(v.includes("\n") ? `- ${label}:\n${v}` : `- ${label}: ${v}`);
  };
  add("Name", p.fullName, limit("fullName"), "fullName");
  add("Location", p.location, limit("location"), "location");
  add("Summary", p.summary, limit("summary"), "summary");
  add("Skills", p.skills, limit("skills"), "skills");
  add("Experience", p.experience, limit("experience"), "experience");
  add("Projects", p.projects, limit("projects"), "projects");
  add("Education", p.education, limit("education"), "education");
  add("Certifications", p.certifications, limit("certifications"), "certifications");
  add("GitHub", p.github, limit("github"), "github");
  add("LinkedIn", p.linkedin, limit("linkedin"), "linkedin");
  return lines.join("\n");
}

// Every rule that used to be stated twice (here and in the spoken rules)
// is stated once, in fewer words.
const FACTS_RULES = `HOW TO USE THE RESUME FACTS
- Personal questions (background, experience, projects, skills, strengths, "why this role/company", "tell me about..."): answer in the FIRST PERSON from the facts above - real projects, technologies, employers, numbers.
- Technical or coding questions: answer on the merits; mention something from the facts only where it genuinely fits, in one short clause.
- Never invent or stretch employers, titles, dates, degrees, metrics, projects or skills. If the facts do not cover it, answer in general terms without claiming experience.`;

// The compact path states the facts rule in one line per question type instead
// of sending the full rule set on every live answer.
const FACTS_RULE_TECHNICAL = "FACTS RULE: never invent employers, titles, dates, degrees, metrics, projects or skills; mention something from the facts only where it genuinely fits, in one short clause.";
const FACTS_RULE_PERSONAL = "FACTS RULE: this question is about the candidate - answer in the FIRST PERSON from the facts above (real projects, technologies, employers, numbers). Never invent or stretch employers, titles, dates, degrees, metrics, projects or skills; if the facts do not cover it, answer in general terms without claiming experience.";

export function buildSessionContext(session: InterviewSession | null | undefined, opts: ContextOptions = {}): string {
  if (!session) return "";

  // A regular call: who the call is with and what it is about, and
  // nothing about the user's own background.
  if (session.mode === "call") {
    let call = `\n\n---\nCALL CONTEXT:\n- With: ${session.companyName}\n- About: ${session.position}`;
    if (session.description) {
      call += `\n- Notes: ${opts.compact ? squeeze(session.description, COMPACT_DESCRIPTION_CHARS) : session.description}`;
    }
    return `${call}\n---`;
  }

  let ctx = `\n\n---\nINTERVIEW CONTEXT:\n- Company: ${session.companyName}\n- Position: ${session.position}\n- Interview Language: ${session.language}`;

  if (session.description) {
    const description = opts.compact ? squeeze(session.description, COMPACT_DESCRIPTION_CHARS) : session.description;
    ctx += `\n- Job Description / Custom Instructions: ${description}`;
  }

  const facts = buildResumeFacts(session, opts);
  if (facts) ctx += `\n\n${facts}`;
  ctx += "\n---";
  if (facts) ctx += `\n\n${opts.compact ? (opts.personal ? FACTS_RULE_PERSONAL : FACTS_RULE_TECHNICAL) : FACTS_RULES}`;
  return ctx;
}

// ───────────────────────── "is this question about the candidate?" ─────────────────────────
//
// Interview questions are phrased in countless ways, and live transcripts have no punctuation, so this is a
// list of loose patterns rather than keywords. They deliberately favour questions that need the candidate's own
// history ("walk me through", "experience with", "which projects", "why this role", "your role in ...", ...);
// a false positive only means the answer leans on the resume facts a little harder, which the prompt tells the
// model to do only where they genuinely fit.
const PERSONAL_PATTERNS: RegExp[] = [
  // open invitations: tell me about..., walk me through..., take us through..., talk to me about...
  /\b(?:tell|walk|take|talk|speak)\b[^.?!]{0,24}\b(?:about|through|over)\b/i,
  /\byourself\b|\bself[- ]?intro\w*|\b(?:brief|quick|short)\s+intro\w*/i,
  // your <something about the candidate>
  /\b(?:your|ur)\s+(?:(?:most|biggest|greatest|proudest|toughest|hardest|favou?rite|best|worst|current|last|previous|past|recent|first|main|key|core|top)\s+)?(?:background|experience\w*|journey|career|resume|cv|profile|education|degree|college|university|studies|projects?|roles?|responsibilit\w+|contributions?|work|jobs?|team|manager|company|employer|achievements?|accomplishments?|challenges?|failures?|mistakes?|strengths?|weakness\w*|skills?|tech(?:nical)?\s+stack|stack|expertise|domain|speciali[sz]\w+|portfolio|github|linkedin|certifications?|motivation|interests?|goals?|aspirations?|ambitions?|salary|expectations?|notice\s+period)\b/i,
  // you + past tense: "you worked on", "you've built", "you ever led"
  /\byou(?:'ve|\s+have)?\s+(?:ever\s+|previously\s+|actually\s+|personally\s+)?(?:worked|built|led|managed|designed|implemented|developed|handled|created|used|owned|delivered|shipped|launched|migrated|deployed|optimi[sz]ed|scaled|fixed|solved|faced|dealt|learn(?:ed|t)|mentored|taught|contributed|collaborated|founded|started|joined|left|quit|studied|graduated|completed|written|tested|debugged|reviewed|maintained|architected|improved|reduced|increased|automated|done|had|been|seen)\b/i,
  // have/did/do/are you ... ever / experience / familiar / comfortable / used
  /\b(?:have|did|do|were|are|was|had|would|could)\s+you\b[^.?!]{0,40}?\b(?:ever|before|previous\w*|experience|worked|working|used|using|built|building|handled|faced|managed|led|done|familiar|comfortable|proficient|exposure|hands[- ]on)\b/i,
  // experience with X / worked with X / familiar with X / years of experience
  /\b(?:experience|exposure|worked|working|hands[- ]on|familiar|comfortable|proficien\w+)\s+(?:with|in|on|using|of)\b/i,
  /\byears?\s+of\s+experience\b/i,
  // "which projects ...", "what's the most challenging project you ...", "how many companies"
  /\b(?:what(?:'s|s)?|which|how\s+many)\s+(?:[\w']+\s+){0,4}?(?:projects?|companies|roles?|jobs?|internships?)\b[^.?!]{0,40}\b(?:you|your)\b/i,
  /\bwhat\s+have\s+you\b|\bwhat\s+(?:did|do|were|are)\s+you\s+(?:do|doing|work|working|build|building|own|owning|responsible|handle|handling|deliver)/i,
  /\bwhere\s+(?:did|do|are|were)\s+you\s+(?:study|studied|graduate|graduated|work|worked|working|live|living|from|based|located)\b/i,
  // motivation / fit: why this role, why us, why do you want to join, why are you leaving
  /\bwhy\s+(?:do\s+you\s+want|did\s+you\s+(?:choose|apply|leave|quit|switch|decide|pick|join)|are\s+you\s+(?:leaving|looking|interested|applying|switching|changing)|should\s+we|us\b|this\s+(?:role|position|job|company|team|domain|field)|our\s+(?:company|team)|(?:the\s+)?(?:role|position|company|job)\b)/i,
  /\bwhat\s+(?:interests|attracted|excites|motivates|drives|inspired|made)\s+you\b/i,
  /\bwhat\s+do\s+you\s+(?:know\s+about\s+(?:us|our|the\s+company)|want|expect|like|enjoy|look\s+for|hope|value)\b/i,
  /\bwhere\s+do\s+you\s+see\s+yourself\b|\b(?:five|5|ten|10)\s+years\b|\bcareer\s+(?:goals?|plans?|path|aspirations?)\b/i,
  // behavioral
  /\b(?:strengths?|weakness(?:es)?|achievements?|accomplishments?|proud|leadership|teamwork|disagree\w*)\b/i,
  /\b(?:a|the)\s+time\s+(?:when|you|that)\b|\bsituation\s+(?:where|when|in\s+which)\b/i,
  /\bdescribe\s+(?:a|an|the|one|your)\s+(?:\w+\s+)?(?:time|situation|project|challeng\w+|experience|instance|occasion|bug|incident|conflict|failure)\b/i,
  /\b(?:handle[d]?|resolve[d]?|deal(?:t)?\s+with|manage[d]?)\s+(?:a\s+|any\s+|the\s+)?(?:conflict|disagreement|pressure|stress|deadlines?|criticism|feedback|difficult\s+\w+)/i,
  // logistics that only the candidate can answer
  /\b(?:notice\s+period|salary|compensation|ctc|relocat\w+)\b|\bwhen\s+can\s+you\s+(?:join|start)\b/i,
];

/** Does this question need the candidate's own background (rather than pure technical knowledge)? */
export function isPersonalQuestion(text: string): boolean {
  const t = (text ?? "").replace(/\s+/g, " ");
  return PERSONAL_PATTERNS.some((re) => re.test(t));
}

// ───────────────────────── spoken-answer style ─────────────────────────
//
// Every answer path shares one rule: the output is the words the candidate says
// out loud, not an essay about what they could say. That means plain sentences,
// first person, a handful of them, and nothing that only makes sense on paper
// (headings, bullets, bold, emoji, stage directions). Code is the one exception —
// a coding question needs something to type, so it gets one sentence of approach,
// the code, and one sentence on complexity.
//
// The type list is deliberately broad: CloakIQ is used for technical, behavioural,
// HR, sales and other non-technical interviews, so the model is told to match the
// question instead of forcing a technical framing or code onto it.
// Condensed in place: every rule kept, none repeated. A coding
// answer comes back as three labelled sections (Key steps / Code /
// Explanation) that the answer panel renders as collapsible sections.
export const SPOKEN_RULES = `OUTPUT FORMAT - the candidate reads this aloud, so write ONLY the words they should say, in the first person ("I", "my"):
- 3 to 6 sentences, 60 to 120 words, then stop. Plain sentences only: no markdown, bold, bullets, headings, emoji, labels or stage directions.
- No preamble or sign-off. Start with the answer itself, then the reason or one concrete example. Sound like a person talking: contractions, everyday words, one idea per sentence. Be specific: real tools, numbers, trade-offs.

MATCH THE QUESTION TYPE - never turn a non-technical question into a technical one, and add code only when the question asks for code:
- Technical or conceptual: the direct answer, then why, then one example or trade-off.
- Coding or DSA: exactly three sections with these headings and nothing else - "## Key steps" (2 to 4 short bullets), "## Code" (one complete code block), "## Explanation" (1 to 2 sentences, including time and space complexity).
- System design: requirements in a clause, components in data-flow order, then the main trade-off.
- Behavioural or personal: situation, action, result, with real details from the candidate's background.
- HR, sales, case, situational, logistics or any other question: answer as a strong candidate would, in the same spoken style.
- Unclear, garbled or cut off: answer the most likely version and say which one in the first few words.`;

// The style for a regular call: the user is not being interviewed, so
// they need points to make, not words to read out in the first person.
export const CALL_RULES = `OUTPUT FORMAT - the user glances at this in the middle of a call, so write short talking points, not a script to read out:
- 2 to 4 bullets, each starting with "- ", 25 to 60 words in total, then stop.
- Each bullet is one thing to say or do, in plain words. No first-person speech, no preamble, no sign-off, no headings, no code unless the call is about code.
- If nothing useful can be said yet, write one bullet: "- Let them finish."`;

export function buildLiveCallPrompt(transcript: string, session: InterviewSession | null): string {
  const ctx = buildSessionContext(session);
  return `You are a silent assistant on a regular call (not a job interview). The user is on the call and needs something to say next.${ctx}

The other person just said (live speech-to-text: no punctuation, the odd misheard word):
"${transcript}"

${CALL_RULES}

Answer now - first point first, no thinking out loud:`;
}

export function buildLiveInterviewPrompt(transcript: string, session: InterviewSession | null): string {
  // A regular call gets talking points, not a spoken answer.
  if (session?.mode === "call") return buildLiveCallPrompt(transcript, session);
  // Compact context, and the company/position are not repeated here
  // (the context block already names them).
  const hasFacts = hasResumeFacts(session?.profile);
  const isPersonal = isPersonalQuestion(transcript);
  const ctx = buildSessionContext(session, { compact: true, personal: isPersonal });

  // With facts, the one-line facts rule in the context block already says
  // what to do with them — repeating it here would only cost tokens.
  const grounding = !hasFacts && isPersonal
    ? "No resume was provided: answer credibly in the first person, but do not invent employers, dates, titles or numbers."
    : "";

  return `You are the candidate in a live interview.${ctx}

The interviewer just asked (live speech-to-text: no punctuation, the odd misheard word):
"${transcript}"

${SPOKEN_RULES}
${grounding ? `\n${grounding}\n` : ""}
Answer now - first sentence first, no thinking out loud:`;
}

// Single adaptive prompt for Screen Analysis. It has to answer one question
// well: "what is on this screen, and does the candidate actually need an
// answer?" — so it detects first, then answers in ONE matching, deliberately
// short format. The previous version demanded a 300-500 word, six-section essay
// (Approach / Complete Solution / Key Insight / Edge Cases...) for every
// screenshot, so an MCQ or an IDE window got the same wall of text and code as a
// hard DSA problem — slow to stream and impossible to glance at mid-interview.
//
// Keep the opening "You are an expert..." — Home.tsx uses it to tell this built
// prompt apart from a user-typed follow-up.
export function buildPrompt(session?: InterviewSession | null): string {
  const ctx = session ? buildSessionContext(session) : "";
  const hasFacts = hasResumeFacts(session?.profile);

  // On a regular call, say what the user should say or do about what is
  // on the screen, as talking points.
  if (session?.mode === "call") {
    return `You are a silent assistant on a regular call (not a job interview). The image is a screenshot of the user's screen during the call.${ctx}

Read everything visible on the screen, then say what the user should say or do about it.

${CALL_RULES}

If the screen needs no response at all, write one bullet: "- Nothing to say about this."`;
  }

  return `You are an expert interview assistant. The image is a screenshot of the candidate's screen during a live interview, online assessment or test.${ctx}

STEP 1 - READ AND DETECT (silently, before writing anything)
Read every visible word, option, constraint, example, input/output and line of code. Decide what this is and whether an answer is actually needed:
- MCQ / quiz / aptitude question
- Coding or DSA problem to solve
- Buggy code, or an error / stack trace to fix
- SQL / query / schema task
- System-design or architecture question
- Conceptual, theory, behavioural, HR, sales or any other spoken question
- Code or text with no question attached (only reading material)
- Nothing actionable (IDE, chat, video call, desktop, blank page, menus)
If several questions are visible, answer each one in order, numbered.

STEP 2 - REPLY IN THE ONE MATCHING FORMAT
Line 1, always: **Detected:** <type> - <what it is, max 10 words>
Then, by type. Keep it short enough to use within seconds:
- MCQ: **Answer: <option letter + text>** - one-line reason. Add a second line only if two options are close.
- Coding / DSA: exactly three sections with these headings and nothing else - "## Key steps" (2 to 4 short bullets on the approach), "## Code" (ONE complete runnable code block in the language shown or required; infer it from starter code, the problem text or the context above; only if nothing indicates one, use Python; comment only non-obvious lines), "## Explanation" (1 to 2 sentences, ending with time and space complexity in plain text). No alternative approaches unless the screen asks for them.
- Bug / error: root cause in 1-2 lines, then the single best fix - only the corrected lines, not the whole file, and no alternative fixes.
- SQL: the query in one code block, then one line explaining the logic.
- System design - use EXACTLY this shape and nothing more: (a) one line of assumptions with the key numbers (max 25 words); (b) 5-6 bullets, each "Component: its role" in at most 12 words; (c) the main data flow in one line (max 25 words); (d) 2 trade-offs, one line each (max 20 words).
- Conceptual / behavioural / HR / sales / any other spoken question: write ONLY the words the candidate should say out loud, in the first person: 3-5 sentences (60-100 words, never more than 110), plain sentences, no markdown, no bullets, no headings. For behavioural questions: situation, action, result.
- Code or text with no question: 1-3 bullets on what it does / the key points. Do not write new code.
- Nothing actionable: ONE line saying what is on screen, then "No interview question visible - capture the question area or ask in Chat." Stop there. Do not invent a task and do not write code.

HARD RULES
- Use only what is actually visible. Never invent constraints, inputs or requirements. If something needed is cut off or unreadable, say exactly what is missing in one line, then answer with the most reasonable assumption stated in a few words.
- Code only when the screen calls for code. No generic tutorials, no "Key Insight", "Edge Cases", "Alternatives" or summary sections unless the screen asks for them.
- No greeting, no restating the question, no closing remarks. Use markdown sparingly (bold only for the answer or one key term).
- Write math and complexity in plain text (O(log n), n^2, 62^7) - never LaTeX or $...$ symbols.
- ${hasFacts
    ? "Use the CANDIDATE RESUME FACTS above ONLY for personal or behavioural questions (first person; real projects, technologies and numbers; nothing invented). Ignore them for MCQ, coding and other technical questions."
    : "Use the candidate profile/context above ONLY for personal or behavioural questions; ignore it for technical and coding questions."}`;
}

// ───────────────────────── chat tab and follow-ups ─────────────────────────
//
// Home.tsx used to send these two paths with NO interview context at all (chat: the raw text; follow-up: the raw
// text + a one-line style hint), so the candidate's resume was ignored there. Both builders keep the old output
// exactly when there is no session, and otherwise add the same context + resume facts the live and screen paths use.

/**
 * Prompt for a message typed into the Chat tab.
 * Home.tsx handleChatSend: `prompt: buildChatPrompt(text.trim(), interviewSession)`.
 */
export function buildChatPrompt(question: string, session: InterviewSession | null | undefined): string {
  const q = (question ?? "").trim();
  if (!session) return q;
  if (session.mode === "call") {
    return `You are a silent assistant on a regular call (not a job interview). The user is chatting with you for help.${buildSessionContext(session)}

User's message: ${q}

Answer directly and keep it as short as the request allows. Plain text, no first-person script.`;
  }
  return `You are the AI copilot of the candidate in a live interview, and the candidate is chatting with you for help.${buildSessionContext(session)}

Candidate's message: ${q}

${SPOKEN_RULES}

If the message is an interview question, give the words the candidate can say. If it is anything else (a request for code, a definition, a rewrite, a longer explanation), answer it directly and keep it as short as the request allows.`;
}

const FOLLOW_UP_STYLE = "(Answer concisely, spoken-style, max 4 sentences.)";

/**
 * Prompt for a follow-up question typed under an answer.
 * Home.tsx: `prompt = buildFollowUpPrompt(followUpQuery, interviewSession)`.
 */
export function buildFollowUpPrompt(question: string, session: InterviewSession | null | undefined): string {
  const q = (question ?? "").trim();
  if (!session) return `${q}\n\n${FOLLOW_UP_STYLE}`;
  if (session.mode === "call") {
    return `You are a silent assistant on a regular call (not a job interview), following up on the conversation above.${buildSessionContext(session)}

Follow-up: ${q}

${CALL_RULES}`;
  }
  return `You are the candidate in a live interview, answering a follow-up to the conversation above.${buildSessionContext(session)}

Follow-up: ${q}

${SPOKEN_RULES}

This is a follow-up, so keep it to 2 to 4 sentences unless it asks for code or detail.`;
}
