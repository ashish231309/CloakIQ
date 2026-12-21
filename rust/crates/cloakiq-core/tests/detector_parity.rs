//! The Rust question detector against the TypeScript one.
//!
//! `fixtures/detector-parity.jsonl` holds what `src/lib/questionDetector.ts`
//! decided for a few thousand sentences and contexts.
//! `node scripts/gen-detector-fixture.mjs` writes it; this test checks that
//! the Rust detector gives the same answer every time.

use cloakiq_core::detector::{detect_question, Context, Reason, Verdict};
use cloakiq_core::json::{self, Value};

const FIXTURE: &str = include_str!("fixtures/detector-parity.jsonl");

fn reason(label: &str) -> Option<Reason> {
    const ALL: [Reason; 20] = [
        Reason::Empty,
        Reason::Filler,
        Reason::SmallTalk,
        Reason::TooShort,
        Reason::Statement,
        Reason::MentionsQuestion,
        Reason::QuestionMark,
        Reason::Opener,
        Reason::OpenerQuestionMark,
        Reason::WhInversion,
        Reason::WhSubject,
        Reason::WhPattern,
        Reason::YesNo,
        Reason::Task,
        Reason::TaskQuestionMark,
        Reason::Phrase,
        Reason::ShortQuestion,
        Reason::Hinglish,
        Reason::OtherLanguage,
        Reason::Topic,
    ];
    ALL.into_iter().find(|r| r.as_str() == label)
}

fn context(record: &Value) -> Context {
    let c = record.at("c");
    let Some(items) = c.as_array() else {
        return Context::default();
    };
    Context {
        after_answer: items[0].as_bool().unwrap_or(false),
        early_in_call: items[1].as_bool().unwrap_or(false),
        confidence: items[2].as_f64().map(|v| v as f32),
    }
}

#[test]
fn the_two_detectors_decide_alike() {
    let mut checked = 0;
    let mut questions = 0;
    let mut complete = 0;
    let mut mismatches = Vec::new();
    for (number, line) in FIXTURE.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let record = json::parse(line).unwrap_or_else(|e| panic!("line {}: {e}", number + 1));
        let label = record.str_at("r");
        let expected = Verdict {
            is_question: record
                .at("q")
                .as_bool()
                .unwrap_or_else(|| panic!("line {}: no q", number + 1)),
            confidence: record
                .at("s")
                .as_f64()
                .unwrap_or_else(|| panic!("line {}: no s", number + 1))
                as f32,
            reason: reason(label)
                .unwrap_or_else(|| panic!("line {}: unknown reason {label:?}", number + 1)),
            complete: record
                .at("k")
                .as_bool()
                .unwrap_or_else(|| panic!("line {}: no k", number + 1)),
        };
        let context = context(&record);
        let got = detect_question(record.str_at("t"), &context);
        if got != expected {
            mismatches.push(format!(
                "line {}: {:?} in {:?}\n  expected {:?}\n  got      {:?}",
                number + 1,
                record.str_at("t"),
                context,
                expected,
                got
            ));
        }
        checked += 1;
        questions += usize::from(got.is_question);
        complete += usize::from(got.complete);
    }
    assert!(
        mismatches.is_empty(),
        "{} of {checked} verdicts differ from the TypeScript detector:\n{}",
        mismatches.len(),
        mismatches
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    // The fixture is only worth something if it is broad and has both answers.
    assert!(checked > 10_000, "only {checked} verdicts in the fixture");
    assert!(
        questions > 1_000,
        "only {questions} questions in the fixture"
    );
    assert!(
        complete > 1_000,
        "only {complete} complete texts in the fixture"
    );
    assert!(
        checked - questions > 1_000,
        "only {} non-questions in the fixture",
        checked - questions
    );
}
