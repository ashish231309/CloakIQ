//! What the question detector decides, and the seam it is plugged in at.
//!
//! The detector itself still lives in `src/lib/questionDetector.ts`. Porting
//! it to Rust, with a fixture that compares both on the same sentences, is
//! the next milestone; until then this module is the contract the live turn
//! logic (`turn.rs`) is written against, and is exercised with a stub.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_carry_the_log_labels() {
        assert_eq!(Reason::SmallTalk.as_str(), "small-talk");
        assert_eq!(Reason::WhInversion.as_str(), "wh-inversion");
        assert_eq!(Reason::OpenerQuestionMark.as_str(), "opener+question-mark");
    }
}
