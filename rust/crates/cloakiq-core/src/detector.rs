//! The question detector: does what was just said need an answer?
//!
//! This is the port of `src/lib/questionDetector.ts` of the Electron app,
//! with the same word lists (`detector_data`), the same scores and the same
//! reasons, so the two builds decide alike. `tests/detector_parity.rs` checks
//! that against a fixture generated from the TypeScript detector.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::detector_data as d;

/// Why the detector decided what it decided. The labels are the ones the
/// Electron app's detector log and its tests use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Empty,
    Filler,
    SmallTalk,
    TooShort,
    Statement,
    MentionsQuestion,
    QuestionMark,
    Opener,
    OpenerQuestionMark,
    WhInversion,
    WhSubject,
    WhPattern,
    YesNo,
    Task,
    TaskQuestionMark,
    Phrase,
    ShortQuestion,
    Hinglish,
    OtherLanguage,
    Topic,
}

impl Reason {
    /// The label as it appears in the detector log.
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::Empty => "empty",
            Reason::Filler => "filler",
            Reason::SmallTalk => "small-talk",
            Reason::TooShort => "too-short",
            Reason::Statement => "statement",
            Reason::MentionsQuestion => "mentions-question",
            Reason::QuestionMark => "question-mark",
            Reason::Opener => "opener",
            Reason::OpenerQuestionMark => "opener+question-mark",
            Reason::WhInversion => "wh-inversion",
            Reason::WhSubject => "wh-subject",
            Reason::WhPattern => "wh-pattern",
            Reason::YesNo => "yes-no",
            Reason::Task => "task",
            Reason::TaskQuestionMark => "task+question-mark",
            Reason::Phrase => "phrase",
            Reason::ShortQuestion => "short-question",
            Reason::Hinglish => "hinglish",
            Reason::OtherLanguage => "other-language",
            Reason::Topic => "topic",
        }
    }
}

/// The detector's decision about one piece of text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Verdict {
    pub is_question: bool,
    pub confidence: f32,
    pub reason: Reason,
    /// The text reads as a finished question rather than a fragment.
    pub complete: bool,
}

/// What the caller knows about the moment the words were said.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Context {
    /// An answer has just been given, so a short phrase is most likely a
    /// follow-up question.
    pub after_answer: bool,
    /// The call has only just started.
    pub early_in_call: bool,
    /// The speech engine's own confidence in the words, 0..1.
    pub confidence: Option<f32>,
}

/// Decides whether a piece of text is a question to answer.
pub trait Detector {
    fn detect(&self, text: &str, context: &Context) -> Verdict;
}

/// The detector itself. It holds nothing, so it is copied freely.
#[derive(Debug, Clone, Copy, Default)]
pub struct QuestionDetector;

impl Detector for QuestionDetector {
    fn detect(&self, text: &str, context: &Context) -> Verdict {
        detect_question(text, context)
    }
}

const THRESHOLD: f32 = 0.7;
const FOLLOW_UP_THRESHOLD: f32 = 0.55;
const STRICT_THRESHOLD: f32 = 0.85;
const LOW_CONFIDENCE: f32 = 0.55;

#[derive(Debug, Clone, Copy, PartialEq)]
struct ClauseScore {
    score: f32,
    reason: Reason,
}

const NO: ClauseScore = ClauseScore {
    score: 0.1,
    reason: Reason::Statement,
};
const TOO_SHORT: ClauseScore = ClauseScore {
    score: 0.15,
    reason: Reason::TooShort,
};

fn score(score: f32, reason: Reason) -> ClauseScore {
    ClauseScore { score, reason }
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `word` appears in `text` with a word boundary on both sides. `word` is ASCII.
fn has_phrase(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(pos) = text[from..].find(word) {
        let start = from + pos;
        let end = start + word.len();
        let before_ok = start == 0 || !is_word_byte(bytes[start - 1]);
        let after_ok = end == bytes.len() || !is_word_byte(bytes[end]);
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

/// Lower-cases, turns quotes and dashes into plain forms, drops everything
/// that is not a letter, a digit, an apostrophe, a question mark or a space,
/// and collapses the spaces.
fn normalize_clause(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let c = match ch {
            '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}' | '`' => '\'',
            '\u{2013}' | '\u{2014}' => ' ',
            _ => ch,
        };
        for lower in c.to_lowercase() {
            if lower.is_alphanumeric() || lower == '\'' || lower == '?' || lower.is_whitespace() {
                out.push(lower);
            } else {
                out.push(' ');
            }
        }
    }
    let mut collapsed = String::with_capacity(out.len());
    let mut space = false;
    for ch in out.chars() {
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if space && !collapsed.is_empty() {
            collapsed.push(' ');
        }
        space = false;
        collapsed.push(ch);
    }
    collapsed
}

fn without_mark(text: &str) -> String {
    text.trim_end_matches(|c: char| c == '?' || c.is_whitespace())
        .trim()
        .to_string()
}

fn words_of(text: &str) -> Vec<&str> {
    text.split(' ').filter(|w| !w.is_empty()).collect()
}

fn has(text: &str, list: &[&str]) -> bool {
    list.contains(&text)
}

/// The phrases of a list, indexed by their first word. Most words of a
/// sentence start no phrase at all, so this turns a walk over a thousand
/// phrases into a lookup and a couple of comparisons.
struct PrefixSet {
    by_first_word: HashMap<String, Vec<String>>,
}

impl PrefixSet {
    fn new(phrases: impl Iterator<Item = &'static str>) -> Self {
        let mut by_first_word: HashMap<String, Vec<String>> = HashMap::new();
        let mut add = |phrase: String| {
            let first = phrase.split(' ').next().unwrap_or("").to_string();
            by_first_word.entry(first).or_default().push(phrase);
        };
        for phrase in phrases {
            add(phrase.to_string());
            if phrase.contains('\'') {
                add(phrase.replace('\'', ""));
            }
        }
        PrefixSet { by_first_word }
    }

    /// The text is the phrase, or starts with it followed by a space.
    fn matches(&self, text: &str) -> bool {
        let first = text.split(' ').next().unwrap_or("");
        let Some(candidates) = self.by_first_word.get(first) else {
            return false;
        };
        candidates.iter().any(|phrase| {
            text == phrase
                || text
                    .strip_prefix(phrase.as_str())
                    .is_some_and(|rest| rest.starts_with(' '))
        })
    }
}

macro_rules! prefix_sets {
    ($($name:ident => $phrases:expr),* $(,)?) => {
        $(
            fn $name() -> &'static PrefixSet {
                static SET: OnceLock<PrefixSet> = OnceLock::new();
                SET.get_or_init(|| PrefixSet::new($phrases))
            }
        )*
    };
}

prefix_sets! {
    small_talk => d::SMALL_TALK.iter().copied(),
    prompt_openers => d::PROMPT_OPENERS.iter().copied(),
    task_openers => d::TASK_OPENERS.iter().copied(),
    ambiguous_tasks => d::AMBIGUOUS_TASKS.iter().copied(),
    hinglish_openers => d::HINGLISH_OPENERS.iter().copied(),
    other_language_openers => d::OTHER_LANGUAGE_OPENERS.iter().flat_map(|list| list.iter().copied()),
}

fn is_small_talk(text: &str) -> bool {
    has(text, d::SMALL_TALK_EXACT) || small_talk().matches(text)
}

fn strip_lead_ins(text: &str) -> String {
    let mut out = text;
    for _ in 0..4 {
        let next = d::LEAD_INS
            .iter()
            .find(|lead| out.starts_with(**lead) && out[lead.len()..].starts_with(' '));
        match next {
            Some(lead) => out = out[lead.len()..].trim(),
            None => break,
        }
    }
    out.to_string()
}

fn mentions_question(text: &str) -> bool {
    has_phrase(text, "question") || has_phrase(text, "questions")
}

fn is_participle(word: &str) -> bool {
    word.len() > 4 && (word.ends_with("ing") || word.ends_with("ed"))
}

fn contraction_ending(word: &str) -> bool {
    word.ends_with("'s") || word.ends_with("'re") || word.ends_with("'d") || word.ends_with("'ll")
}

fn is_wh(word: Option<&str>) -> bool {
    let Some(word) = word else { return false };
    if has(word, d::WH_WORDS) {
        return true;
    }
    ["what", "who", "where", "when", "why", "how", "which"]
        .iter()
        .any(|base| word.strip_prefix(base).is_some_and(contraction_ending))
}

fn coding_phrases() -> &'static Vec<&'static str> {
    static PHRASES: OnceLock<Vec<&'static str>> = OnceLock::new();
    PHRASES.get_or_init(|| {
        d::CODING_WORDS
            .iter()
            .copied()
            .filter(|w| w.contains(' '))
            .collect()
    })
}

fn has_coding_word(words: &[&str], text: &str) -> bool {
    words.iter().any(|w| d::CODING_WORDS.contains(w))
        || coding_phrases().iter().any(|p| text.contains(p))
}

fn consonant_y(base: &str) -> bool {
    let b = base.as_bytes();
    b.len() >= 2
        && b[b.len() - 1] == b'y'
        && !matches!(b[b.len() - 2], b'a' | b'e' | b'i' | b'o' | b'u')
}

fn third_person(base: &str) -> String {
    if base.ends_with('s')
        || base.ends_with('x')
        || base.ends_with('z')
        || base.ends_with("ch")
        || base.ends_with("sh")
        || base.ends_with('o')
    {
        return format!("{base}es");
    }
    if consonant_y(base) {
        return format!("{}ies", &base[..base.len() - 1]);
    }
    format!("{base}s")
}

fn past_tense(base: &str) -> String {
    if base.ends_with('e') {
        return format!("{base}d");
    }
    if consonant_y(base) {
        return format!("{}ied", &base[..base.len() - 1]);
    }
    if base.ends_with('c') {
        return format!("{base}ked");
    }
    format!("{base}ed")
}

/// Every verb that can follow a wh-word in a subject question.
fn subject_verbs() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| {
        let mut set = HashSet::new();
        for w in d::VERBS
            .iter()
            .chain(d::SUBJECT_VERB_BASES)
            .chain(d::SUBJECT_VERBS_EXTRA)
        {
            set.insert((*w).to_string());
        }
        for base in d::SUBJECT_VERB_BASES {
            set.insert(third_person(base));
            set.insert(past_tense(base));
        }
        set
    })
}

/// Phrases that are a question whatever else the clause says.
fn question_phrases(text: &str) -> bool {
    const PHRASES: &[&str] = &[
        "any questions",
        "any other questions",
        "question for me",
        "question for us",
        "questions for me",
        "questions for us",
        "anything you want to ask",
        "anything you would like to ask",
        "anything you like to ask",
        "anything you want to know",
        "anything you would like to know",
        "anything you like to know",
        "what questions",
        "do you have questions",
        "do you have any questions",
        "do you want to ask anything",
        "is there anything you want to ask",
        "is there anything you would like to ask",
        "what would you like to ask",
        "any doubts",
        "any queries",
        "koi question",
        "koi sawaal",
        "koi doubt",
        "sawaal hai",
    ];
    if PHRASES.iter().any(|p| has_phrase(text, p)) {
        return true;
    }
    static MORE: OnceLock<Vec<String>> = OnceLock::new();
    let more = MORE.get_or_init(|| {
        let mut out = Vec::new();
        for who in ["you", "we"] {
            for want in ["want", "would like", "like", "need"] {
                for what in ["add", "ask", "say", "share", "mention", "know"] {
                    out.push(format!("anything else {who} {want} to {what}"));
                }
            }
        }
        for what in ["add", "ask", "say", "share", "mention"] {
            out.push(format!("anything else to {what}"));
        }
        out
    });
    more.iter().any(|p| has_phrase(text, p))
}

fn turkish_anywhere(text: &str) -> bool {
    let padded = format!(" {text} ");
    d::TURKISH_ANYWHERE
        .iter()
        .any(|w| padded.contains(&format!(" {w} ")))
}

fn cjk_question(text: &str) -> bool {
    d::CJK_QUESTION_WORDS.iter().any(|w| text.contains(w))
        || d::CJK_QUESTION_ENDINGS.iter().any(|w| text.ends_with(w))
        || d::CJK_PROMPTS.iter().any(|w| text.contains(w))
}

/// "Let me ask you about ..." and the other ways to announce a question.
fn ask_intro(text: &str) -> bool {
    const INTROS: &[&str] = &[
        "let me ask",
        "i want to ask",
        "i'd like to ask",
        "id like to ask",
        "i would like to ask",
        "can i ask",
        "may i ask",
        "could i ask",
    ];
    const FOLLOW: &[&str] = &[
        "about", "how", "what", "why", "when", "where", "who", "which", "whether", "if",
    ];
    for intro in INTROS {
        let Some(rest) = text.strip_prefix(intro) else {
            continue;
        };
        let rest = rest.strip_prefix(" you").unwrap_or(rest);
        let Some(after) = rest.strip_prefix(' ') else {
            continue;
        };
        for follow in FOLLOW {
            if let Some(tail) = after.strip_prefix(follow) {
                if tail.is_empty() || !is_word_byte(tail.as_bytes()[0]) {
                    return true;
                }
            }
        }
    }
    false
}

/// Scores one clause. `explicit` is set when the speaker marked it with a
/// question mark (or it is the tag of a statement that ends in one).
fn score_clause(raw_clause: &str, explicit: bool) -> ClauseScore {
    let text = normalize_clause(raw_clause);
    if text.is_empty() {
        return score(0.0, Reason::Empty);
    }
    let bare = without_mark(&text);
    let words = words_of(&bare);
    if has(&bare, d::FILLERS) {
        return score(0.05, Reason::Filler);
    }
    if is_small_talk(&bare) {
        return score(0.05, Reason::SmallTalk);
    }
    if question_phrases(&bare) {
        return score(0.85, Reason::Phrase);
    }
    if !explicit && words.len() <= 3 && has(&bare, d::SHORT_QUESTIONS) {
        return score(0.75, Reason::ShortQuestion);
    }
    let core = strip_lead_ins(&bare);
    if has(&core, d::FILLERS) {
        return score(0.05, Reason::Filler);
    }
    if is_small_talk(&core) {
        return score(0.05, Reason::SmallTalk);
    }
    if has(&core, d::ANNOUNCEMENTS) {
        return score(0.2, Reason::Statement);
    }
    let core_words = words_of(&core);
    let w0 = core_words.first().copied();
    let w1 = core_words.get(1).copied();
    if turkish_anywhere(&core) || cjk_question(&core) {
        return score(if explicit { 0.97 } else { 0.88 }, Reason::OtherLanguage);
    }
    if !explicit && core_words.len() < 2 {
        return TOO_SHORT;
    }
    if !explicit && core_words.len() <= 3 && has(&core, d::SHORT_QUESTIONS) {
        return score(0.75, Reason::ShortQuestion);
    }
    let short = !explicit && core_words.len() < 4;
    if let (Some(w0), Some(w1)) = (w0, w1) {
        if has(w0, d::AUX) && has(w1, d::SUBJECT) {
            if short {
                return TOO_SHORT;
            }
            return score(if explicit { 0.97 } else { 0.88 }, Reason::YesNo);
        }
    }
    if let Some(w0) = w0.filter(|w| is_wh(Some(w))) {
        let mut inverted = contraction_ending(w0);
        if !inverted {
            for i in 1..=4 {
                let Some(aux) = core_words.get(i).copied().filter(|a| has(a, d::AUX)) else {
                    continue;
                };
                let _ = aux;
                if w0 == "how" && i > 1 {
                    break;
                }
                if core_words[1..i].iter().any(|w| has(w, d::BLOCKING_SUBJECT)) {
                    break;
                }
                if core_words
                    .get(i + 1)
                    .copied()
                    .is_some_and(|n| has(n, d::SUBJECT) || is_participle(n))
                {
                    inverted = true;
                    break;
                }
            }
        }
        if inverted {
            if short {
                return TOO_SHORT;
            }
            return score(if explicit { 0.97 } else { 0.92 }, Reason::WhInversion);
        }
        for i in 1..=2 {
            let Some(verb) = core_words.get(i).copied() else {
                break;
            };
            if has(verb, d::BLOCKING_SUBJECT) {
                break;
            }
            if !subject_verbs().contains(verb) {
                continue;
            }
            if core_words
                .get(i + 1)
                .copied()
                .is_some_and(|a| has(a, d::AUX))
            {
                break;
            }
            if short
                && !(i == 1
                    && core_words
                        .get(2)
                        .copied()
                        .is_some_and(|w| has(w, d::OBJECT_PRONOUNS)))
            {
                return TOO_SHORT;
            }
            return score(if explicit { 0.97 } else { 0.9 }, Reason::WhSubject);
        }
        let first_two = core_words
            .iter()
            .take(2)
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        if has(&first_two, d::WH_PATTERNS) {
            if short && core_words.len() < 3 {
                return TOO_SHORT;
            }
            return score(if explicit { 0.97 } else { 0.88 }, Reason::WhPattern);
        }
        if (w0 == "whose" || w0 == "whom") && w1.is_none_or(|w| !has(w, d::BLOCKING_SUBJECT)) {
            if short {
                return TOO_SHORT;
            }
            return score(if explicit { 0.97 } else { 0.8 }, Reason::WhPattern);
        }
        if w1.is_some_and(|w| has(w, d::BLOCKING_SUBJECT)) {
            return if explicit {
                score(0.95, Reason::QuestionMark)
            } else {
                NO
            };
        }
        return if explicit {
            score(0.95, Reason::QuestionMark)
        } else {
            score(0.55, Reason::Topic)
        };
    }
    if ask_intro(&core) {
        return score(0.85, Reason::Opener);
    }
    if prompt_openers().matches(&core) {
        return if explicit {
            score(0.99, Reason::OpenerQuestionMark)
        } else {
            score(0.85, Reason::Opener)
        };
    }
    if task_openers().matches(&core) {
        return if explicit {
            score(0.9, Reason::TaskQuestionMark)
        } else {
            score(0.72, Reason::Task)
        };
    }
    if ambiguous_tasks().matches(&core) && !w1.is_some_and(|w| has(w, d::FIRST_PERSON)) {
        let imperative = !w0.is_some_and(|w| has(w, d::TEMPORAL))
            || w1.is_some_and(|w| has(w, d::TEMPORAL_VERBS));
        if imperative && has_coding_word(&core_words, &core) {
            return if explicit {
                score(0.9, Reason::TaskQuestionMark)
            } else {
                score(0.7, Reason::Task)
            };
        }
    }
    if hinglish_openers().matches(&core) {
        return score(if explicit { 0.97 } else { 0.85 }, Reason::Hinglish);
    }
    if other_language_openers().matches(&core) {
        return score(if explicit { 0.97 } else { 0.85 }, Reason::OtherLanguage);
    }
    if explicit {
        return if words.len() >= 2 {
            score(0.95, Reason::QuestionMark)
        } else {
            score(0.3, Reason::TooShort)
        };
    }
    if mentions_question(&bare) {
        return score(0.3, Reason::MentionsQuestion);
    }
    let has_verb = words.iter().any(|w| has(w, d::VERBS) || has(w, d::AUX));
    if !has_verb && words.len() <= 6 {
        return if words.len() >= 2 {
            score(0.55, Reason::Topic)
        } else {
            TOO_SHORT
        };
    }
    if words.len() < 4 {
        return TOO_SHORT;
    }
    NO
}

/// Does the text read as a finished question rather than a fragment?
pub fn is_complete_question(raw: &str) -> bool {
    let text = normalize_clause(raw);
    if text.is_empty() {
        return false;
    }
    if text.ends_with('?') {
        return true;
    }
    let bare = without_mark(&text);
    if bare.is_empty() {
        return false;
    }
    if has(&bare, d::SHORT_QUESTIONS) {
        return true;
    }
    let words = words_of(&bare);
    if words.len() < 4 {
        return false;
    }
    let last = words[words.len() - 1];
    if has(last, d::INCOMPLETE_ENDINGS) {
        return false;
    }
    let last_two = format!("{} {}", words[words.len() - 2], last);
    if has(&last_two, d::INCOMPLETE_PAIRS) {
        return false;
    }
    let has_verb = words.iter().any(|w| has(w, d::VERBS) || has(w, d::AUX));
    has_verb || words.len() >= 7
}

struct Sentence {
    text: String,
    /// The sentence ended with a question mark.
    mark: bool,
}

fn is_terminator(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | ';')
}

fn split_sentences(text: &str) -> Vec<Sentence> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if is_terminator(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !is_terminator(chars[i]) {
            i += 1;
        }
        let end = i;
        let mut mark = false;
        while i < chars.len() && is_terminator(chars[i]) {
            if chars[i] == '?' {
                mark = true;
            }
            i += 1;
        }
        let clean: String = chars[start..end]
            .iter()
            .collect::<String>()
            .trim()
            .to_string();
        if !clean.is_empty() {
            out.push(Sentence { text: clean, mark });
        }
    }
    out
}

const CONJUNCTIONS: &[&str] = &[
    "and", "but", "so", "then", "also", "because", "although", "though", "since", "while",
    "whereas", "however", "plus", "or",
];

/// Splits on a comma, a colon, a spaced dash or a conjunction.
fn split_soft(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut last = 0;
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = None;
        if bytes[i] == b',' || bytes[i] == b':' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            matched = Some(j);
        } else if bytes[i].is_ascii_whitespace() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'-') {
                let mut k = j + 1;
                let spaces = k;
                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k > spaces {
                    matched = Some(k);
                }
            }
            if matched.is_none() {
                for conjunction in CONJUNCTIONS {
                    if bytes[j..].starts_with(conjunction.as_bytes()) {
                        let mut k = j + conjunction.len();
                        let spaces = k;
                        while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                            k += 1;
                        }
                        if k > spaces {
                            matched = Some(k);
                            break;
                        }
                    }
                }
            }
        }
        match matched {
            Some(j) if j > i => {
                parts.push(&text[last..i]);
                last = j;
                i = j;
            }
            _ => i += 1,
        }
    }
    parts.push(&text[last..]);
    parts
}

const REAL_TAGS: &[&str] = &[
    "right",
    "correct",
    "isn't it",
    "isnt it",
    "is that right",
    "is that correct",
    "is that clear",
    "don't you think",
    "dont you think",
    "am i right",
    "isn't that right",
    "isnt that right",
    "true",
    "yes",
    "no",
    "yeah",
];

const LOGISTICS_TAGS: &[&str] = &["okay", "ok", "is that okay", "does that make sense"];

/// The sentence ends with a comma and one of the tags.
fn ends_with_tag(text: &str, tags: &[&str]) -> bool {
    match text.rfind(',') {
        Some(cut) => {
            let tail = text[cut + 1..].trim_start();
            tags.contains(&tail)
        }
        None => false,
    }
}

/// Decides whether `raw` is a question to answer.
pub fn detect_question(raw: &str, context: &Context) -> Verdict {
    let original: String = raw
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let complete = is_complete_question(raw);
    let not_a_question = |confidence: f32, reason: Reason, complete: bool| Verdict {
        is_question: false,
        confidence,
        reason,
        complete,
    };
    if original.is_empty() {
        return not_a_question(0.0, Reason::Empty, false);
    }
    let bare = without_mark(&normalize_clause(&original));
    if bare.is_empty() {
        return not_a_question(0.0, Reason::Empty, false);
    }
    let sentences = split_sentences(&original);
    if has(&bare, d::FILLERS) {
        return not_a_question(0.05, Reason::Filler, complete);
    }
    if sentences.len() <= 1 && is_small_talk(&bare) {
        return not_a_question(0.05, Reason::SmallTalk, complete);
    }
    let mut best = score(0.0, Reason::Statement);
    for sentence in &sentences {
        let real_tag = ends_with_tag(&sentence.text, REAL_TAGS);
        let logistics_tag = !real_tag && ends_with_tag(&sentence.text, LOGISTICS_TAGS);
        if real_tag || logistics_tag {
            let Some(cut) = sentence.text.rfind(',') else {
                continue;
            };
            let parts = [
                (&sentence.text[..cut], sentence.mark || real_tag),
                (&sentence.text[cut + 1..], true),
            ];
            for (part, explicit) in parts {
                let mut candidates = vec![part];
                candidates.extend(split_soft(part));
                for candidate in candidates {
                    let scored = score_clause(candidate, explicit);
                    if scored.score > best.score {
                        best = scored;
                    }
                }
            }
            continue;
        }
        let mut candidates = vec![sentence.text.as_str()];
        candidates.extend(split_soft(&sentence.text));
        for candidate in candidates {
            let scored = score_clause(candidate, sentence.mark);
            if scored.score > best.score {
                best = scored;
            }
        }
    }
    let mut threshold = if context.after_answer {
        FOLLOW_UP_THRESHOLD
    } else {
        THRESHOLD
    };
    let is_task = matches!(best.reason, Reason::Task | Reason::TaskQuestionMark);
    if context.early_in_call && !is_task {
        threshold = threshold.max(STRICT_THRESHOLD);
    }
    if context.confidence.is_some_and(|c| c < LOW_CONFIDENCE) {
        threshold = threshold.max(STRICT_THRESHOLD);
    }
    Verdict {
        is_question: best.score >= threshold,
        confidence: best.score,
        reason: best.reason,
        complete,
    }
}

/// The same decision, as a plain yes or no.
pub fn is_question(raw: &str, context: &Context) -> bool {
    detect_question(raw, context).is_question
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(text: &str) -> Verdict {
        detect_question(text, &Context::default())
    }

    #[test]
    fn reasons_carry_the_log_labels() {
        assert_eq!(Reason::SmallTalk.as_str(), "small-talk");
        assert_eq!(Reason::WhInversion.as_str(), "wh-inversion");
        assert_eq!(Reason::OpenerQuestionMark.as_str(), "opener+question-mark");
    }

    #[test]
    fn a_wh_question_with_inversion_is_a_question() {
        let v = verdict("how would you design a rate limiter");
        assert!(v.is_question);
        assert_eq!(v.reason, Reason::WhInversion);
        assert!(v.complete);
    }

    #[test]
    fn an_unfinished_question_is_still_a_question() {
        let v = verdict("how would you design a");
        assert!(v.is_question);
        assert!(!v.complete);
    }

    #[test]
    fn a_statement_with_a_tag_is_a_question() {
        let v = verdict("the time complexity is o(n), is that right");
        assert!(v.is_question);
        assert_eq!(v.reason, Reason::YesNo);
    }

    #[test]
    fn small_talk_and_fillers_are_not_questions() {
        assert_eq!(verdict("good morning").reason, Reason::SmallTalk);
        assert_eq!(verdict("okay thanks").reason, Reason::Filler);
        assert!(!verdict("good morning").is_question);
        assert!(!verdict("okay thanks").is_question);
    }

    #[test]
    fn a_task_is_a_question() {
        let v = verdict("write a function to reverse a linked list");
        assert!(v.is_question);
        assert_eq!(v.reason, Reason::Task);
        assert!(!v.complete);
    }

    #[test]
    fn a_statement_is_not_a_question() {
        let v = verdict("we deployed the service last week");
        assert!(!v.is_question);
        assert_eq!(v.reason, Reason::Statement);
        // Split at the conjunction, the shorter half is what is left over.
        let joined = verdict("we deployed the service last week and it went fine");
        assert!(!joined.is_question);
        assert_eq!(joined.reason, Reason::TooShort);
    }

    #[test]
    fn the_context_moves_the_threshold() {
        let text = "how changes are deployed";
        let plain = detect_question(text, &Context::default());
        assert!(!plain.is_question);
        assert_eq!(plain.reason, Reason::Topic);
        let early = detect_question(
            text,
            &Context {
                early_in_call: true,
                ..Context::default()
            },
        );
        assert!(!early.is_question);
    }

    #[test]
    fn a_question_mark_makes_it_explicit() {
        let v = verdict("you worked at infosys?");
        assert!(v.is_question);
        assert_eq!(v.reason, Reason::QuestionMark);
    }

    #[test]
    fn another_language_is_recognised() {
        let v = verdict("¿cómo funciona el garbage collector?");
        assert!(v.is_question);
        assert_eq!(v.reason, Reason::OtherLanguage);
    }
}
