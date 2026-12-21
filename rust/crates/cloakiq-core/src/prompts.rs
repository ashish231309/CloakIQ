//! The prompts sent to a model.
//!
//! Ported from `src/lib/prompts.ts`; the wording itself is in
//! [`crate::prompts_data`]. `tests/prompts_parity.rs` checks every prompt
//! this builds against the TypeScript.

use std::sync::OnceLock;

use crate::prompts_data::{
    CALL_RULES, FACTS_HEADER, FACTS_RULES, FACTS_RULE_PERSONAL, FACTS_RULE_TECHNICAL,
    FOLLOW_UP_STYLE, PERSONAL_PATTERNS, SCREEN_CALL, SCREEN_INTERVIEW_BODY,
    SCREEN_INTERVIEW_PREFIX, SCREEN_WITHOUT_FACTS, SCREEN_WITH_FACTS, SPOKEN_RULES,
};
use crate::regex::Regex;
use crate::store::{CandidateProfile, InterviewSession, Mode};
use crate::text;

/// How much of the session context a prompt gets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContextOptions {
    /// The short form, used while the interviewer is speaking.
    pub compact: bool,
    /// The question is about the candidate, so the resume matters even in the
    /// short form.
    pub personal: bool,
}

/// One field of the resume, and how much of it a prompt keeps.
struct Field {
    label: &'static str,
    key: &'static str,
    full: usize,
    /// The limit in the short form; 0 leaves the field out.
    compact: usize,
    /// Whether the field is about the work rather than the person.
    technical: bool,
}

const FIELDS: [Field; 10] = [
    Field {
        label: "Name",
        key: "fullName",
        full: 80,
        compact: 80,
        technical: false,
    },
    Field {
        label: "Location",
        key: "location",
        full: 80,
        compact: 0,
        technical: false,
    },
    Field {
        label: "Summary",
        key: "summary",
        full: 600,
        compact: 220,
        technical: true,
    },
    Field {
        label: "Skills",
        key: "skills",
        full: 600,
        compact: 200,
        technical: true,
    },
    Field {
        label: "Experience",
        key: "experience",
        full: 1400,
        compact: 450,
        technical: true,
    },
    Field {
        label: "Projects",
        key: "projects",
        full: 1400,
        compact: 450,
        technical: true,
    },
    Field {
        label: "Education",
        key: "education",
        full: 350,
        compact: 150,
        technical: false,
    },
    Field {
        label: "Certifications",
        key: "certifications",
        full: 350,
        compact: 120,
        technical: false,
    },
    Field {
        label: "GitHub",
        key: "github",
        full: 100,
        compact: 0,
        technical: false,
    },
    Field {
        label: "LinkedIn",
        key: "linkedin",
        full: 100,
        compact: 0,
        technical: false,
    },
];

/// How much of the job description the short form keeps.
const COMPACT_DESCRIPTION_CHARS: usize = 350;

/// A rough count of the tokens in `text`: a quarter of its length.
pub fn estimate_tokens(text: &str) -> usize {
    text::utf16_len(text).div_ceil(4)
}

/// Whether the resume says anything a prompt could use.
pub fn has_resume_facts(profile: Option<&CandidateProfile>) -> bool {
    let Some(profile) = profile else {
        return false;
    };
    [
        "fullName",
        "summary",
        "skills",
        "experience",
        "projects",
        "education",
        "certifications",
    ]
    .iter()
    .any(|key| !text::trim(profile.field(key)).is_empty())
}

/// Tidies free text and cuts it to `max` characters, at a line or word break
/// when there is one in the last two fifths.
pub fn squeeze(raw: &str, max: usize) -> String {
    let mut tidy = String::with_capacity(raw.len());
    // \r\n and \r become \n.
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            tidy.push('\n');
        } else {
            tidy.push(c);
        }
    }
    // Runs of spaces, tabs and the other horizontal blanks become one space.
    let mut spaced = String::with_capacity(tidy.len());
    let mut in_blank = false;
    for c in tidy.chars() {
        if matches!(c, ' ' | '\t' | '\u{c}' | '\u{b}' | '\u{a0}') {
            in_blank = true;
        } else {
            if in_blank {
                spaced.push(' ');
                in_blank = false;
            }
            spaced.push(c);
        }
    }
    if in_blank {
        spaced.push(' ');
    }
    // One space on either side of a line break goes.
    let mut lined = String::with_capacity(spaced.len());
    let mut chars = spaced.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            if lined.ends_with(' ') {
                lined.pop();
            }
            lined.push('\n');
            if chars.peek() == Some(&' ') {
                chars.next();
            }
        } else {
            lined.push(c);
        }
    }
    // Blank lines go.
    let mut collapsed = String::with_capacity(lined.len());
    let mut newlines = 0;
    for c in lined.chars() {
        if c == '\n' {
            newlines += 1;
            if newlines == 1 {
                collapsed.push('\n');
            }
        } else {
            newlines = 0;
            collapsed.push(c);
        }
    }
    let tidy = text::trim(&collapsed);
    if text::utf16_len(tidy) <= max {
        return tidy.to_string();
    }

    let units: Vec<u16> = tidy.encode_utf16().collect();
    let head = &units[..max.min(units.len())];
    let last_newline = head.iter().rposition(|unit| *unit == 0x0a);
    let last_space = head.iter().rposition(|unit| *unit == 0x20);
    let threshold = max as f64 * 0.6;
    let at = match (last_newline, last_space) {
        (Some(at), _) if at as f64 > threshold => at,
        (_, Some(at)) if at as f64 > threshold => at,
        _ => max,
    };
    let mut out = text::trim_end(&String::from_utf16_lossy(&head[..at])).to_string();
    out.push('…');
    out
}

/// The resume as the model is told about it, or `""` when there is nothing
/// to tell.
pub fn build_resume_facts(session: Option<&InterviewSession>, opts: ContextOptions) -> String {
    let Some(session) = session else {
        return String::new();
    };
    if session.mode == Mode::Call {
        return String::new();
    }
    let Some(profile) = session
        .profile
        .as_ref()
        .filter(|profile| has_resume_facts(Some(profile)))
    else {
        return String::new();
    };
    let mut lines = vec![if opts.compact {
        format!("{FACTS_HEADER}:")
    } else {
        format!(
            "{FACTS_HEADER} (the candidate's real background - the ONLY source for claims about their own past):"
        )
    }];
    for field in FIELDS {
        if opts.compact && (field.compact == 0 || (!opts.personal && !field.technical)) {
            continue;
        }
        let limit = if opts.compact {
            field.compact
        } else {
            field.full
        };
        let value = squeeze(profile.field(field.key), limit);
        if value.is_empty() {
            continue;
        }
        lines.push(if value.contains('\n') {
            format!("- {}:\n{value}", field.label)
        } else {
            format!("- {}: {value}", field.label)
        });
    }
    lines.join("\n")
}

/// What the model is told about the session: who, what, and the resume.
pub fn build_session_context(session: Option<&InterviewSession>, opts: ContextOptions) -> String {
    let Some(session) = session else {
        return String::new();
    };
    if session.mode == Mode::Call {
        let mut call = format!(
            "\n\n---\nCALL CONTEXT:\n- With: {}\n- About: {}",
            session.company_name, session.position
        );
        if !session.description.is_empty() {
            let notes = if opts.compact {
                squeeze(&session.description, COMPACT_DESCRIPTION_CHARS)
            } else {
                session.description.clone()
            };
            call.push_str("\n- Notes: ");
            call.push_str(&notes);
        }
        call.push_str("\n---");
        return call;
    }

    let mut context = format!(
        "\n\n---\nINTERVIEW CONTEXT:\n- Company: {}\n- Position: {}\n- Interview Language: {}",
        session.company_name, session.position, session.language
    );
    if !session.description.is_empty() {
        let description = if opts.compact {
            squeeze(&session.description, COMPACT_DESCRIPTION_CHARS)
        } else {
            session.description.clone()
        };
        context.push_str("\n- Job Description / Custom Instructions: ");
        context.push_str(&description);
    }
    let facts = build_resume_facts(Some(session), opts);
    if !facts.is_empty() {
        context.push_str("\n\n");
        context.push_str(&facts);
    }
    context.push_str("\n---");
    if !facts.is_empty() {
        context.push_str("\n\n");
        context.push_str(if opts.compact {
            if opts.personal {
                FACTS_RULE_PERSONAL
            } else {
                FACTS_RULE_TECHNICAL
            }
        } else {
            FACTS_RULES
        });
    }
    context
}

fn personal_patterns() -> &'static [Regex] {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        PERSONAL_PATTERNS
            .iter()
            .map(|pattern| {
                Regex::new(pattern, true)
                    .unwrap_or_else(|err| panic!("a pattern from src/lib/prompts.ts: {err}"))
            })
            .collect()
    })
}

/// Whether a question is about the candidate - their background, their
/// experience, why they want the job - rather than about the work itself.
pub fn is_personal_question(text: &str) -> bool {
    let flat = text::collapse_whitespace(text);
    personal_patterns()
        .iter()
        .any(|regex| regex.is_match(&flat))
}

/// The prompt for what was just said in a regular call.
pub fn build_live_call_prompt(transcript: &str, session: Option<&InterviewSession>) -> String {
    let context = build_session_context(session, ContextOptions::default());
    format!(
        "You are a silent assistant on a regular call (not a job interview). The user is on the call and needs something to say next.{context}\n\nThe other person just said (live speech-to-text: no punctuation, the odd misheard word):\n\"{transcript}\"\n\n{CALL_RULES}\n\nAnswer now - first point first, no thinking out loud:"
    )
}

/// The prompt for what the interviewer just said.
pub fn build_live_prompt(transcript: &str, session: Option<&InterviewSession>) -> String {
    if session.is_some_and(|session| session.mode == Mode::Call) {
        return build_live_call_prompt(transcript, session);
    }
    let has_facts = has_resume_facts(session.and_then(|session| session.profile.as_ref()));
    let personal = is_personal_question(transcript);
    let context = build_session_context(
        session,
        ContextOptions {
            compact: true,
            personal,
        },
    );
    let grounding = if !has_facts && personal {
        "\nNo resume was provided: answer credibly in the first person, but do not invent employers, dates, titles or numbers.\n"
    } else {
        ""
    };
    format!(
        "You are the candidate in a live interview.{context}\n\nThe interviewer just asked (live speech-to-text: no punctuation, the odd misheard word):\n\"{transcript}\"\n\n{SPOKEN_RULES}\n{grounding}\nAnswer now - first sentence first, no thinking out loud:"
    )
}

/// The prompt for a screenshot.
pub fn build_screen_prompt(session: Option<&InterviewSession>) -> String {
    let context = build_session_context(session, ContextOptions::default());
    if session.is_some_and(|session| session.mode == Mode::Call) {
        return SCREEN_CALL
            .replace("${ctx}", &context)
            .replace("${CALL_RULES}", CALL_RULES);
    }
    let has_facts = has_resume_facts(session.and_then(|session| session.profile.as_ref()));
    let closing = if has_facts {
        SCREEN_WITH_FACTS
    } else {
        SCREEN_WITHOUT_FACTS
    };
    format!("{SCREEN_INTERVIEW_PREFIX}{context}{SCREEN_INTERVIEW_BODY}{closing}")
}

/// The prompt for a message typed into the chat.
pub fn build_chat_prompt(question: &str, session: Option<&InterviewSession>) -> String {
    let question = text::trim(question);
    let Some(session) = session else {
        return question.to_string();
    };
    let context = build_session_context(Some(session), ContextOptions::default());
    if session.mode == Mode::Call {
        return format!(
            "You are a silent assistant on a regular call (not a job interview). The user is chatting with you for help.{context}\n\nUser's message: {question}\n\nAnswer directly and keep it as short as the request allows. Plain text, no first-person script."
        );
    }
    format!(
        "You are the AI copilot of the candidate in a live interview, and the candidate is chatting with you for help.{context}\n\nCandidate's message: {question}\n\n{SPOKEN_RULES}\n\nIf the message is an interview question, give the words the candidate can say. If it is anything else (a request for code, a definition, a rewrite, a longer explanation), answer it directly and keep it as short as the request allows."
    )
}

/// The prompt for a follow-up typed under an answer.
pub fn build_follow_up_prompt(question: &str, session: Option<&InterviewSession>) -> String {
    let question = text::trim(question);
    let Some(session) = session else {
        return format!("{question}\n\n{FOLLOW_UP_STYLE}");
    };
    let context = build_session_context(Some(session), ContextOptions::default());
    if session.mode == Mode::Call {
        return format!(
            "You are a silent assistant on a regular call (not a job interview), following up on the conversation above.{context}\n\nFollow-up: {question}\n\n{CALL_RULES}"
        );
    }
    format!(
        "You are the candidate in a live interview, answering a follow-up to the conversation above.{context}\n\nFollow-up: {question}\n\n{SPOKEN_RULES}\n\nThis is a follow-up, so keep it to 2 to 4 sentences unless it asks for code or detail."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> CandidateProfile {
        CandidateProfile {
            full_name: "Ada Lovelace".to_string(),
            location: "London".to_string(),
            summary: "Backend engineer.".to_string(),
            skills: "Rust, Postgres".to_string(),
            experience: "Engineer at Acme".to_string(),
            projects: "A compiler".to_string(),
            education: "BSc Mathematics".to_string(),
            certifications: "AWS".to_string(),
            github: "github.com/ada".to_string(),
            linkedin: "linkedin.com/in/ada".to_string(),
            ..CandidateProfile::default()
        }
    }

    fn interview() -> InterviewSession {
        InterviewSession {
            mode: Mode::Interview,
            company_name: "Acme".to_string(),
            position: "Backend Engineer".to_string(),
            language: "English".to_string(),
            description: "Build payment services.".to_string(),
            profile: Some(profile()),
        }
    }

    fn call() -> InterviewSession {
        InterviewSession {
            mode: Mode::Call,
            company_name: "Sam".to_string(),
            position: "A catch-up".to_string(),
            language: "English".to_string(),
            description: String::new(),
            profile: Some(profile()),
        }
    }

    #[test]
    fn squeeze_tidies_and_cuts() {
        assert_eq!(squeeze("  a \t b  ", 80), "a b");
        assert_eq!(squeeze("a\r\nb\rc", 80), "a\nb\nc");
        assert_eq!(squeeze("a \n b", 80), "a\nb");
        assert_eq!(squeeze("a\n\n\n\nb", 80), "a\nb");
        assert_eq!(squeeze("a\u{a0}\u{a0}b", 80), "a b");
        assert_eq!(squeeze("", 80), "");
        // Nothing to cut.
        assert_eq!(squeeze("abcdefghij", 10), "abcdefghij");
        // Cut at the last space, which is past three fifths of the limit.
        assert_eq!(squeeze("aaaa bbbb cc", 10), "aaaa bbbb…");
        // A space before three fifths is not a good place to cut.
        assert_eq!(squeeze("aaa bbbbbbbbbb", 10), "aaa bbbbbb…");
        // No break at all.
        assert_eq!(squeeze("abcdefghijkl", 10), "abcdefghij…");
        // A line break past three fifths wins over a later space.
        assert_eq!(squeeze("aaaa\nbbbb cc", 10), "aaaa\nbbbb…");
        assert_eq!(squeeze("aaaaaaa\nbb cc", 10), "aaaaaaa…");
        // Lengths are counted the way JavaScript counts them.
        assert_eq!(squeeze("😀😀😀😀😀😀", 10), "😀😀😀😀😀…");
    }

    #[test]
    fn tokens_are_a_quarter_of_the_length() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abc"), 1);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens("😀"), 1);
    }

    #[test]
    fn a_resume_counts_only_when_it_says_something() {
        assert!(!has_resume_facts(None));
        assert!(!has_resume_facts(Some(&CandidateProfile::default())));
        assert!(!has_resume_facts(Some(&CandidateProfile {
            email: "ada@example.com".to_string(),
            phone: "123".to_string(),
            location: "London".to_string(),
            ..CandidateProfile::default()
        })));
        assert!(has_resume_facts(Some(&CandidateProfile {
            summary: " ".to_string(),
            projects: " A compiler ".to_string(),
            ..CandidateProfile::default()
        })));
    }

    #[test]
    fn the_full_context_carries_the_whole_resume() {
        let session = interview();
        let facts = build_resume_facts(Some(&session), ContextOptions::default());
        assert!(facts.starts_with(
            "CANDIDATE RESUME FACTS (the candidate's real background - the ONLY source for claims about their own past):\n- Name: Ada Lovelace"
        ));
        assert!(facts.contains("\n- Location: London"));
        assert!(facts.contains("\n- GitHub: github.com/ada"));
        assert!(facts.contains("\n- LinkedIn: linkedin.com/in/ada"));
        assert!(facts.ends_with("- LinkedIn: linkedin.com/in/ada"));

        let context = build_session_context(Some(&session), ContextOptions::default());
        assert!(context.starts_with(
            "\n\n---\nINTERVIEW CONTEXT:\n- Company: Acme\n- Position: Backend Engineer\n- Interview Language: English\n- Job Description / Custom Instructions: Build payment services.\n\nCANDIDATE RESUME FACTS"
        ));
        assert!(context.contains("\n---\n\nHOW TO USE THE RESUME FACTS\n- Personal questions"));
        assert!(context.ends_with(
            "If the facts do not cover it, answer in general terms without claiming experience."
        ));
        assert!(!context.contains("FACTS RULE:"));
    }

    #[test]
    fn the_short_context_keeps_what_the_question_needs() {
        let session = interview();
        // A technical question: the work, not the person.
        let technical = build_resume_facts(
            Some(&session),
            ContextOptions {
                compact: true,
                personal: false,
            },
        );
        assert!(technical.starts_with("CANDIDATE RESUME FACTS:\n- Summary: Backend engineer."));
        assert!(technical.contains("\n- Skills: Rust, Postgres"));
        assert!(!technical.contains("Name"));
        assert!(!technical.contains("Education"));

        // A personal question: the person, without the links.
        let personal = build_resume_facts(
            Some(&session),
            ContextOptions {
                compact: true,
                personal: true,
            },
        );
        assert!(personal.starts_with("CANDIDATE RESUME FACTS:\n- Name: Ada Lovelace"));
        assert!(personal.contains("\n- Education: BSc Mathematics"));
        assert!(personal.contains("\n- Certifications: AWS"));
        assert!(!personal.contains("Location"));
        assert!(!personal.contains("GitHub"));

        let context = build_session_context(
            Some(&session),
            ContextOptions {
                compact: true,
                personal: false,
            },
        );
        assert!(context.ends_with(
            "\n---\n\nFACTS RULE: never invent employers, titles, dates, degrees, metrics, projects or skills; mention something from the facts only where it genuinely fits, in one short clause."
        ));
        let context = build_session_context(
            Some(&session),
            ContextOptions {
                compact: true,
                personal: true,
            },
        );
        assert!(context.contains("\n---\n\nFACTS RULE: this question is about the candidate"));
        assert!(context.ends_with("answer in general terms without claiming experience."));
    }

    #[test]
    fn a_call_has_no_resume_in_its_context() {
        let session = call();
        assert_eq!(
            build_resume_facts(Some(&session), ContextOptions::default()),
            ""
        );
        assert_eq!(
            build_session_context(Some(&session), ContextOptions::default()),
            "\n\n---\nCALL CONTEXT:\n- With: Sam\n- About: A catch-up\n---"
        );
        let mut with_notes = session.clone();
        with_notes.description = "Ask about the budget.".to_string();
        assert_eq!(
            build_session_context(Some(&with_notes), ContextOptions::default()),
            "\n\n---\nCALL CONTEXT:\n- With: Sam\n- About: A catch-up\n- Notes: Ask about the budget.\n---"
        );
    }

    #[test]
    fn no_session_means_no_context() {
        assert_eq!(build_session_context(None, ContextOptions::default()), "");
        assert_eq!(build_resume_facts(None, ContextOptions::default()), "");
        let session = InterviewSession {
            profile: None,
            ..interview()
        };
        let context = build_session_context(Some(&session), ContextOptions::default());
        assert!(context.ends_with("\n---"));
        assert!(!context.contains("RESUME FACTS"));
    }

    #[test]
    fn personal_questions_are_recognised() {
        for question in [
            "tell me about yourself",
            "Walk me through your resume",
            "what is your biggest strength",
            "have you ever worked with kubernetes",
            "why do you want this role",
            "where do you see yourself in five years",
            "describe a time when you disagreed with your manager",
            "what is your current notice period",
            "how many years of experience do you have",
        ] {
            assert!(is_personal_question(question), "{question}");
        }
        for question in [
            "what is a binary search tree",
            "how would you design a rate limiter",
            "write a function to reverse a linked list",
            "what is the time complexity of quicksort",
            "explain the CAP theorem",
        ] {
            assert!(!is_personal_question(question), "{question}");
        }
        // The check does not care about line breaks or repeated spaces.
        assert!(is_personal_question("tell   me\nabout yourself"));
    }

    #[test]
    fn the_live_prompt_follows_the_question() {
        let session = interview();
        let technical = build_live_prompt("what is a b tree", Some(&session));
        assert!(technical.starts_with("You are the candidate in a live interview.\n\n---"));
        assert!(technical.contains("\"what is a b tree\"\n\nOUTPUT FORMAT"));
        assert!(technical.ends_with("\n\nAnswer now - first sentence first, no thinking out loud:"));
        assert!(!technical.contains("No resume was provided"));

        let personal = build_live_prompt("tell me about yourself", Some(&session));
        assert!(personal.contains("- Name: Ada Lovelace"));
        assert!(!personal.contains("No resume was provided"));

        // Without a resume, a personal question is answered without inventing one.
        let mut no_resume = session.clone();
        no_resume.profile = None;
        let personal = build_live_prompt("tell me about yourself", Some(&no_resume));
        assert!(personal.contains(
            "\n\nNo resume was provided: answer credibly in the first person, but do not invent employers, dates, titles or numbers.\n\nAnswer now"
        ));
        let technical = build_live_prompt("what is a b tree", Some(&no_resume));
        assert!(!technical.contains("No resume was provided"));

        let call = build_live_prompt("can you send the file", Some(&call()));
        assert!(call.starts_with(
            "You are a silent assistant on a regular call (not a job interview). The user is on the call and needs something to say next.\n\n---\nCALL CONTEXT:"
        ));
        assert!(call.contains(
            "The other person just said (live speech-to-text: no punctuation, the odd misheard word):\n\"can you send the file\"\n\nOUTPUT FORMAT"
        ));
        assert!(call.ends_with("Answer now - first point first, no thinking out loud:"));
    }

    #[test]
    fn the_screen_prompt_says_whether_there_is_a_resume() {
        let with_resume = build_screen_prompt(Some(&interview()));
        assert!(with_resume.starts_with(
            "You are an expert interview assistant. The image is a screenshot of the candidate's screen during a live interview, online assessment or test.\n\n---\nINTERVIEW CONTEXT:"
        ));
        assert!(with_resume.ends_with("Ignore them for MCQ, coding and other technical questions."));
        assert!(with_resume.contains("\"## Key steps\""));

        let mut no_resume = interview();
        no_resume.profile = None;
        let without = build_screen_prompt(Some(&no_resume));
        assert!(without.ends_with(
            "Use the candidate profile/context above ONLY for personal or behavioural questions; ignore it for technical and coding questions."
        ));

        let none = build_screen_prompt(None);
        assert!(none.starts_with(
            "You are an expert interview assistant. The image is a screenshot of the candidate's screen during a live interview, online assessment or test.\n\nSTEP 1"
        ));

        let call = build_screen_prompt(Some(&call()));
        assert!(call.starts_with(
            "You are a silent assistant on a regular call (not a job interview). The image is a screenshot of the user's screen during the call.\n\n---\nCALL CONTEXT:"
        ));
        assert!(call.ends_with("If the screen needs no response at all, write one bullet: \"- Nothing to say about this.\""));
        assert!(!call.contains("${"));
    }

    #[test]
    fn chat_and_follow_up_prompts() {
        let session = interview();
        assert_eq!(build_chat_prompt("  hi  ", None), "hi");
        assert_eq!(
            build_follow_up_prompt("why", None),
            "why\n\n(Answer concisely, spoken-style, max 4 sentences.)"
        );

        let chat = build_chat_prompt("explain monads", Some(&session));
        assert!(chat.starts_with(
            "You are the AI copilot of the candidate in a live interview, and the candidate is chatting with you for help."
        ));
        assert!(chat.contains("\nCandidate's message: explain monads\n\nOUTPUT FORMAT"));
        assert!(chat.ends_with("answer it directly and keep it as short as the request allows."));

        let follow_up = build_follow_up_prompt("and why not", Some(&session));
        assert!(follow_up.starts_with(
            "You are the candidate in a live interview, answering a follow-up to the conversation above."
        ));
        assert!(follow_up.ends_with(
            "This is a follow-up, so keep it to 2 to 4 sentences unless it asks for code or detail."
        ));

        let call = call();
        let chat = build_chat_prompt("what now", Some(&call));
        assert!(chat.ends_with(
            "User's message: what now\n\nAnswer directly and keep it as short as the request allows. Plain text, no first-person script."
        ));
        let follow_up = build_follow_up_prompt("and then", Some(&call));
        assert!(follow_up.starts_with(
            "You are a silent assistant on a regular call (not a job interview), following up on the conversation above."
        ));
        assert!(
            follow_up.contains("\nFollow-up: and then\n\nOUTPUT FORMAT - the user glances at this")
        );
    }
}
