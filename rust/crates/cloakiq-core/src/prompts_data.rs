//! The wording of the prompts.
//!
//! These are the text constants of `src/lib/prompts.ts`, kept as they are
//! there so that both apps ask a model for the same thing. The prompts
//! themselves are assembled in [`crate::prompts`], which is checked against
//! the TypeScript by `tests/prompts_parity.rs`.

pub const FACTS_HEADER: &str = r###"CANDIDATE RESUME FACTS"###;

pub const FACTS_RULES: &str = r###"HOW TO USE THE RESUME FACTS
- Personal questions (background, experience, projects, skills, strengths, "why this role/company", "tell me about..."): answer in the FIRST PERSON from the facts above - real projects, technologies, employers, numbers.
- Technical or coding questions: answer on the merits; mention something from the facts only where it genuinely fits, in one short clause.
- Never invent or stretch employers, titles, dates, degrees, metrics, projects or skills. If the facts do not cover it, answer in general terms without claiming experience."###;

pub const FACTS_RULE_TECHNICAL: &str = r###"FACTS RULE: never invent employers, titles, dates, degrees, metrics, projects or skills; mention something from the facts only where it genuinely fits, in one short clause."###;

pub const FACTS_RULE_PERSONAL: &str = r###"FACTS RULE: this question is about the candidate - answer in the FIRST PERSON from the facts above (real projects, technologies, employers, numbers). Never invent or stretch employers, titles, dates, degrees, metrics, projects or skills; if the facts do not cover it, answer in general terms without claiming experience."###;

pub const SPOKEN_RULES: &str = r###"OUTPUT FORMAT - the candidate reads this aloud, so write ONLY the words they should say, in the first person ("I", "my"):
- 3 to 6 sentences, 60 to 120 words, then stop. Plain sentences only: no markdown, bold, bullets, headings, emoji, labels or stage directions.
- No preamble or sign-off. Start with the answer itself, then the reason or one concrete example. Sound like a person talking: contractions, everyday words, one idea per sentence. Be specific: real tools, numbers, trade-offs.

MATCH THE QUESTION TYPE - never turn a non-technical question into a technical one, and add code only when the question asks for code:
- Technical or conceptual: the direct answer, then why, then one example or trade-off.
- Coding or DSA: exactly three sections with these headings and nothing else - "## Key steps" (2 to 4 short bullets), "## Code" (one complete code block), "## Explanation" (1 to 2 sentences, including time and space complexity).
- System design: requirements in a clause, components in data-flow order, then the main trade-off.
- Behavioural or personal: situation, action, result, with real details from the candidate's background.
- HR, sales, case, situational, logistics or any other question: answer as a strong candidate would, in the same spoken style.
- Unclear, garbled or cut off: answer the most likely version and say which one in the first few words."###;

pub const CALL_RULES: &str = concat!(
    r###"OUTPUT FORMAT - the user glances at this in the middle of a call, so write short talking points, not a script to read out:
- 2 to 4 bullets, each starting with "- ", 25 to 60 words in total, then stop.
- Each bullet is one thing to say or do, in plain words. No first-person speech, no preamble, no sign-off, no headings, no code unless the call is about code.
- If nothing useful can be said yet, write one bullet: "- Let them finish."###,
    "\""
);

pub const FOLLOW_UP_STYLE: &str = r###"(Answer concisely, spoken-style, max 4 sentences.)"###;

/// The questions that are about the candidate rather than about the work.
/// Each entry is a JavaScript regular expression, used with the `i` flag.
pub const PERSONAL_PATTERNS: [&str; 19] = [
    r###"\b(?:tell|walk|take|talk|speak)\b[^.?!]{0,24}\b(?:about|through|over)\b"###,
    r###"\byourself\b|\bself[- ]?intro\w*|\b(?:brief|quick|short)\s+intro\w*"###,
    r###"\b(?:your|ur)\s+(?:(?:most|biggest|greatest|proudest|toughest|hardest|favou?rite|best|worst|current|last|previous|past|recent|first|main|key|core|top)\s+)?(?:background|experience\w*|journey|career|resume|cv|profile|education|degree|college|university|studies|projects?|roles?|responsibilit\w+|contributions?|work|jobs?|team|manager|company|employer|achievements?|accomplishments?|challenges?|failures?|mistakes?|strengths?|weakness\w*|skills?|tech(?:nical)?\s+stack|stack|expertise|domain|speciali[sz]\w+|portfolio|github|linkedin|certifications?|motivation|interests?|goals?|aspirations?|ambitions?|salary|expectations?|notice\s+period)\b"###,
    r###"\byou(?:'ve|\s+have)?\s+(?:ever\s+|previously\s+|actually\s+|personally\s+)?(?:worked|built|led|managed|designed|implemented|developed|handled|created|used|owned|delivered|shipped|launched|migrated|deployed|optimi[sz]ed|scaled|fixed|solved|faced|dealt|learn(?:ed|t)|mentored|taught|contributed|collaborated|founded|started|joined|left|quit|studied|graduated|completed|written|tested|debugged|reviewed|maintained|architected|improved|reduced|increased|automated|done|had|been|seen)\b"###,
    r###"\b(?:have|did|do|were|are|was|had|would|could)\s+you\b[^.?!]{0,40}?\b(?:ever|before|previous\w*|experience|worked|working|used|using|built|building|handled|faced|managed|led|done|familiar|comfortable|proficient|exposure|hands[- ]on)\b"###,
    r###"\b(?:experience|exposure|worked|working|hands[- ]on|familiar|comfortable|proficien\w+)\s+(?:with|in|on|using|of)\b"###,
    r###"\byears?\s+of\s+experience\b"###,
    r###"\b(?:what(?:'s|s)?|which|how\s+many)\s+(?:[\w']+\s+){0,4}?(?:projects?|companies|roles?|jobs?|internships?)\b[^.?!]{0,40}\b(?:you|your)\b"###,
    r###"\bwhat\s+have\s+you\b|\bwhat\s+(?:did|do|were|are)\s+you\s+(?:do|doing|work|working|build|building|own|owning|responsible|handle|handling|deliver)"###,
    r###"\bwhere\s+(?:did|do|are|were)\s+you\s+(?:study|studied|graduate|graduated|work|worked|working|live|living|from|based|located)\b"###,
    r###"\bwhy\s+(?:do\s+you\s+want|did\s+you\s+(?:choose|apply|leave|quit|switch|decide|pick|join)|are\s+you\s+(?:leaving|looking|interested|applying|switching|changing)|should\s+we|us\b|this\s+(?:role|position|job|company|team|domain|field)|our\s+(?:company|team)|(?:the\s+)?(?:role|position|company|job)\b)"###,
    r###"\bwhat\s+(?:interests|attracted|excites|motivates|drives|inspired|made)\s+you\b"###,
    r###"\bwhat\s+do\s+you\s+(?:know\s+about\s+(?:us|our|the\s+company)|want|expect|like|enjoy|look\s+for|hope|value)\b"###,
    r###"\bwhere\s+do\s+you\s+see\s+yourself\b|\b(?:five|5|ten|10)\s+years\b|\bcareer\s+(?:goals?|plans?|path|aspirations?)\b"###,
    r###"\b(?:strengths?|weakness(?:es)?|achievements?|accomplishments?|proud|leadership|teamwork|disagree\w*)\b"###,
    r###"\b(?:a|the)\s+time\s+(?:when|you|that)\b|\bsituation\s+(?:where|when|in\s+which)\b"###,
    r###"\bdescribe\s+(?:a|an|the|one|your)\s+(?:\w+\s+)?(?:time|situation|project|challeng\w+|experience|instance|occasion|bug|incident|conflict|failure)\b"###,
    r###"\b(?:handle[d]?|resolve[d]?|deal(?:t)?\s+with|manage[d]?)\s+(?:a\s+|any\s+|the\s+)?(?:conflict|disagreement|pressure|stress|deadlines?|criticism|feedback|difficult\s+\w+)"###,
    r###"\b(?:notice\s+period|salary|compensation|ctc|relocat\w+)\b|\bwhen\s+can\s+you\s+(?:join|start)\b"###,
];

/// The screenshot prompt for a regular call. `${ctx}` and `${CALL_RULES}`
/// are filled in when the prompt is built.
pub const SCREEN_CALL: &str = concat!(
    r###"You are a silent assistant on a regular call (not a job interview). The image is a screenshot of the user's screen during the call.${ctx}

Read everything visible on the screen, then say what the user should say or do about it.

${CALL_RULES}

If the screen needs no response at all, write one bullet: "- Nothing to say about this."###,
    "\""
);

/// The screenshot prompt for an interview, up to the session context.
pub const SCREEN_INTERVIEW_PREFIX: &str = r###"You are an expert interview assistant. The image is a screenshot of the candidate's screen during a live interview, online assessment or test."###;

/// The rest of the screenshot prompt for an interview, up to the closing
/// line that depends on whether a resume was provided.
pub const SCREEN_INTERVIEW_BODY: &str = r###"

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
- "###;

/// That closing line when the candidate's resume is part of the context.
pub const SCREEN_WITH_FACTS: &str = r###"Use the CANDIDATE RESUME FACTS above ONLY for personal or behavioural questions (first person; real projects, technologies and numbers; nothing invented). Ignore them for MCQ, coding and other technical questions."###;

/// That closing line when it is not.
pub const SCREEN_WITHOUT_FACTS: &str = r###"Use the candidate profile/context above ONLY for personal or behavioural questions; ignore it for technical and coding questions."###;
