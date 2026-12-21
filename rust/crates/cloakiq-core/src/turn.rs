//! When a live utterance becomes a question to answer.
//!
//! This is the timing half of the live flow in `src/pages/Home.tsx`, with the
//! timers turned into deadlines the caller polls, so that it can be tested
//! without waiting: the caller feeds in what the speech engine reported and
//! the time it happened, and asks `poll` whether something is due.
//!
//! The rule, in short: a question that reads as finished is answered as soon
//! as the engine reports that the speaker has stopped. One that stops
//! mid-sentence waits, because the speaker is probably still talking, and is
//! never answered from the idle fallback while that may be so. Words that
//! arrive after the engine said the speaker had stopped cancel that signal,
//! and so does the engine's voice-activity event that someone has started
//! talking again.

use crate::detector::{Context, Detector, Reason, Verdict};

/// How long after the engine's end-of-speech a finished question is answered.
pub const END_GRACE_MS: u64 = 200;
/// The same, for a question that reads as unfinished.
pub const UNFINISHED_GRACE_MS: u64 = 1_200;
/// The fallback when the engine reports no end-of-speech at all.
pub const IDLE_FALLBACK_MS: u64 = 3_000;
/// The same, for a question that reads as unfinished.
pub const UNFINISHED_IDLE_MS: u64 = 6_000;
/// How long after an answer a short phrase counts as a follow-up question.
pub const AFTER_ANSWER_MS: u64 = 30_000;
/// How long the start of a call is treated as small talk.
pub const EARLY_CALL_MS: u64 = 20_000;
/// How much of what was said without being a question is kept as context.
pub const CONTEXT_CHARS: usize = 600;

/// What the speech engine (or the user) just did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event<'a> {
    /// The words on screen changed: final text plus whatever is interim.
    /// `has_final` is false while nothing has been finalised yet.
    Text { text: &'a str, has_final: bool },
    /// The engine's own end-of-speech signal (`speech_final` or
    /// `UtteranceEnd`).
    EndOfSpeech,
    /// The engine's voice-activity signal that someone has started talking.
    SpeechStarted,
    /// Ctrl+0: send what was heard, whatever the detector thought. An empty
    /// text means nothing is on screen, and what was set aside as context is
    /// sent instead.
    ManualSend { text: &'a str },
}

impl<'a> Event<'a> {
    /// Final words on screen.
    pub fn words(text: &'a str) -> Self {
        Event::Text {
            text,
            has_final: true,
        }
    }

    /// Words that are still interim: shown, but never acted on.
    pub fn interim(text: &'a str) -> Self {
        Event::Text {
            text,
            has_final: false,
        }
    }
}

/// What became due.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// A question to answer. `question` is the text to send: the words, with
    /// what was said before them as context when there was any.
    Ask {
        question: String,
        detected_at: u64,
        manual: bool,
        context: Context,
    },
    /// Not a question: nothing to answer. The text is kept as context for
    /// the next question.
    Skip {
        text: String,
        verdict: Verdict,
        context: Context,
    },
    /// Ctrl+0 with nothing to send.
    Nothing,
}

/// The live turn: what has been said, what the engine signalled, and when
/// something is due.
pub struct TurnTracker<D> {
    detector: D,
    live: bool,
    busy: bool,
    text: String,
    has_final: bool,
    last_text_at: u64,
    end_at: u64,
    end_pending: bool,
    grace_deadline: Option<u64>,
    idle_deadline: Option<u64>,
    context: String,
    after_answer_at: Option<u64>,
    live_started_at: u64,
    confidence: Option<f32>,
}

impl<D: Detector> TurnTracker<D> {
    pub fn new(detector: D) -> Self {
        TurnTracker {
            detector,
            live: false,
            busy: false,
            text: String::new(),
            has_final: false,
            last_text_at: 0,
            end_at: 0,
            end_pending: false,
            grace_deadline: None,
            idle_deadline: None,
            context: String::new(),
            after_answer_at: None,
            live_started_at: 0,
            confidence: None,
        }
    }

    /// Live listening started: a new call begins with nothing remembered.
    pub fn start(&mut self, now: u64) {
        self.live = true;
        self.busy = false;
        self.text.clear();
        self.has_final = false;
        self.last_text_at = 0;
        self.end_at = 0;
        self.end_pending = false;
        self.grace_deadline = None;
        self.idle_deadline = None;
        self.context.clear();
        self.after_answer_at = None;
        self.live_started_at = now;
        self.confidence = None;
    }

    /// Live listening stopped.
    pub fn stop(&mut self) {
        self.live = false;
        self.text.clear();
        self.has_final = false;
        self.end_pending = false;
        self.grace_deadline = None;
        self.idle_deadline = None;
    }

    /// The app is, or is no longer, writing an answer. While it is, nothing
    /// is due; when it finishes, what was pending is armed again.
    pub fn set_busy(&mut self, busy: bool, now: u64) {
        if busy == self.busy {
            return;
        }
        self.busy = busy;
        self.grace_deadline = None;
        self.idle_deadline = None;
        if !busy {
            self.arm(now);
        }
    }

    /// The speech engine's confidence in the words on screen, 0..1.
    pub fn set_confidence(&mut self, confidence: Option<f32>) {
        self.confidence = confidence;
    }

    /// The words on screen.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What was said without being a question, kept for the next one.
    pub fn context(&self) -> &str {
        &self.context
    }

    /// What the caller knows about this moment, for the detector.
    pub fn context_at(&self, now: u64) -> Context {
        let after_answer = match self.after_answer_at {
            Some(at) => now.saturating_sub(at) < AFTER_ANSWER_MS,
            None => false,
        };
        let early_in_call = now.saturating_sub(self.live_started_at) < EARLY_CALL_MS;
        Context {
            after_answer,
            early_in_call,
            confidence: self.confidence,
        }
    }

    /// What the detector makes of the words so far, for the "forming
    /// question" state. None while there is nothing final to judge.
    pub fn current_verdict(&self, now: u64) -> Option<Verdict> {
        let text = self.text.trim();
        if text.is_empty() || !self.has_final {
            return None;
        }
        Some(self.detector.detect(text, &self.context_at(now)))
    }

    /// Records what the engine (or the user) just did. A manual send is
    /// answered at once; everything else only changes what is due when.
    pub fn on_event(&mut self, now: u64, event: Event) -> Option<Outcome> {
        match event {
            Event::Text { text, has_final } => {
                let text = text.trim();
                let changed = text != self.text.as_str();
                if changed {
                    self.text.clear();
                    self.text.push_str(text);
                    self.last_text_at = now;
                }
                self.has_final = has_final;
                // Words that arrive after the engine said the speaker had
                // stopped cancel that: the speaker had not finished.
                let still_ending = self.end_pending && !changed;
                self.end_pending = still_ending && !self.text.is_empty();
                self.arm(now);
                None
            }
            Event::EndOfSpeech => {
                self.end_at = now;
                self.end_pending = true;
                self.arm(now);
                None
            }
            Event::SpeechStarted => {
                // Someone has started talking again before the answer began:
                // what was about to be asked waits for the new words.
                self.arm(now);
                let pending = self.end_pending && self.grace_deadline.is_some();
                if pending {
                    self.grace_deadline = Some(now + UNFINISHED_GRACE_MS);
                }
                None
            }
            Event::ManualSend { text } => Some(self.manual_send(now, text)),
        }
    }

    /// The earliest moment something is due, if anything is.
    pub fn next_deadline(&self) -> Option<u64> {
        match (self.grace_deadline, self.idle_deadline) {
            (Some(grace), Some(idle)) => Some(grace.min(idle)),
            (Some(grace), None) => Some(grace),
            (None, Some(idle)) => Some(idle),
            (None, None) => None,
        }
    }

    /// Fires what is due at `now`, if anything is.
    pub fn poll(&mut self, now: u64) -> Option<Outcome> {
        let grace_due = self.grace_deadline.is_some_and(|d| d <= now);
        let idle_due = self.idle_deadline.is_some_and(|d| d <= now);
        if !grace_due && !idle_due {
            return None;
        }
        let detected_at = if grace_due {
            self.end_at
        } else {
            self.last_text_at
        };
        self.fire(detected_at, now)
    }

    /// Arms what the current state calls for. Every event re-arms, exactly
    /// as every run of the effect in `Home.tsx` restarts its timers.
    fn arm(&mut self, now: u64) {
        self.grace_deadline = None;
        self.idle_deadline = None;
        if !self.live || self.busy {
            return;
        }
        if self.text.is_empty() || !self.has_final {
            return;
        }
        let context = self.context_at(now);
        let complete = self.detector.detect(&self.text, &context).complete;
        if self.end_pending {
            let grace = if complete {
                END_GRACE_MS
            } else {
                UNFINISHED_GRACE_MS
            };
            self.grace_deadline = Some(now + grace);
        }
        let idle = if complete {
            IDLE_FALLBACK_MS
        } else {
            UNFINISHED_IDLE_MS
        };
        self.idle_deadline = Some(now + idle);
    }

    fn fire(&mut self, detected_at: u64, now: u64) -> Option<Outcome> {
        self.grace_deadline = None;
        self.idle_deadline = None;
        if !self.live || self.busy {
            return None;
        }
        let current = self.text.trim().to_string();
        if current.is_empty() {
            return None;
        }
        self.text.clear();
        self.has_final = false;
        self.end_pending = false;
        let context = self.context_at(now);
        let verdict = self.detector.detect(&current, &context);
        if !verdict.is_question {
            self.remember(&current);
            // "Okay, good" between an answer and its follow-up changes
            // nothing; a real statement means the conversation has moved on.
            let acknowledgement = matches!(verdict.reason, Reason::Filler | Reason::SmallTalk);
            if !acknowledgement {
                self.after_answer_at = None;
            }
            return Some(Outcome::Skip {
                text: current,
                verdict,
                context,
            });
        }
        let question = if self.context.is_empty() {
            current
        } else {
            format!("{}\n{}", self.context, current)
        };
        self.context.clear();
        self.after_answer_at = Some(now);
        Some(Outcome::Ask {
            question,
            detected_at,
            manual: false,
            context,
        })
    }

    fn manual_send(&mut self, now: u64, text: &str) -> Outcome {
        let sent = if text.trim().is_empty() {
            self.context.clone()
        } else {
            text.trim().to_string()
        };
        if sent.is_empty() {
            return Outcome::Nothing;
        }
        self.text.clear();
        self.has_final = false;
        self.end_pending = false;
        self.grace_deadline = None;
        self.idle_deadline = None;
        self.context.clear();
        let context = self.context_at(now);
        self.after_answer_at = Some(now);
        Outcome::Ask {
            question: sent,
            detected_at: now,
            manual: true,
            context,
        }
    }

    /// Keeps what was said without being a question, capped at the newest
    /// `CONTEXT_CHARS` characters.
    fn remember(&mut self, text: &str) {
        if !self.context.is_empty() {
            self.context.push(' ');
        }
        self.context.push_str(text);
        let chars: Vec<char> = self.context.chars().collect();
        if chars.len() > CONTEXT_CHARS {
            let kept: String = chars[chars.len() - CONTEXT_CHARS..].iter().collect();
            self.context = kept;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for the detector: anything that starts with "how" or
    /// "what" is a question, a question that ends on "a" is unfinished, and
    /// "your notice period" is a question only right after an answer.
    struct Stub;

    impl Detector for Stub {
        fn detect(&self, text: &str, context: &Context) -> Verdict {
            if text == "okay good" {
                return Verdict {
                    is_question: false,
                    confidence: 0.05,
                    reason: Reason::Filler,
                    complete: true,
                };
            }
            let follow_up = context.after_answer && text == "your notice period";
            let is_question = text.starts_with("how") || text.starts_with("what") || follow_up;
            Verdict {
                is_question,
                confidence: if is_question { 0.9 } else { 0.2 },
                reason: if is_question {
                    Reason::WhInversion
                } else {
                    Reason::Statement
                },
                complete: !text.ends_with(" a"),
            }
        }
    }

    fn tracker() -> TurnTracker<Stub> {
        let mut tracker = TurnTracker::new(Stub);
        tracker.start(0);
        tracker
    }

    #[test]
    fn a_finished_question_is_asked_after_the_short_grace() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("what is a closure"));
        assert_eq!(t.next_deadline(), Some(1_000 + IDLE_FALLBACK_MS));
        t.on_event(1_100, Event::EndOfSpeech);
        assert_eq!(t.next_deadline(), Some(1_100 + END_GRACE_MS));
        assert_eq!(t.poll(1_200), None);
        match t.poll(1_300) {
            Some(Outcome::Ask {
                question,
                detected_at,
                manual,
                ..
            }) => {
                assert_eq!(question, "what is a closure");
                assert_eq!(detected_at, 1_100);
                assert!(!manual);
            }
            other => panic!("expected an answer to be asked, got {other:?}"),
        }
        assert_eq!(t.next_deadline(), None);
    }

    #[test]
    fn the_idle_fallback_answers_when_the_engine_says_nothing() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("what is a closure"));
        assert_eq!(t.poll(1_000 + IDLE_FALLBACK_MS - 1), None);
        match t.poll(1_000 + IDLE_FALLBACK_MS) {
            Some(Outcome::Ask { detected_at, .. }) => assert_eq!(detected_at, 1_000),
            other => panic!("expected an answer to be asked, got {other:?}"),
        }
    }

    #[test]
    fn an_unfinished_question_is_not_asked_from_the_idle_timer() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("how would you design a"));
        assert_eq!(t.next_deadline(), Some(1_000 + UNFINISHED_IDLE_MS));
        let verdict = t.current_verdict(1_000).expect("a verdict");
        assert!(verdict.is_question);
        assert!(!verdict.complete);
        // The old three-second fallback would have fired here.
        assert_eq!(t.poll(4_000), None);
        t.on_event(4_100, Event::words("how would you design a rate limiter"));
        t.on_event(4_200, Event::EndOfSpeech);
        assert_eq!(t.next_deadline(), Some(4_200 + END_GRACE_MS));
        match t.poll(4_400) {
            Some(Outcome::Ask { question, .. }) => {
                assert_eq!(question, "how would you design a rate limiter")
            }
            other => panic!("expected an answer to be asked, got {other:?}"),
        }
    }

    #[test]
    fn words_after_the_end_of_speech_cancel_it() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("what is a closure"));
        t.on_event(1_050, Event::EndOfSpeech);
        t.on_event(1_100, Event::words("what is a closure in rust"));
        // No end of speech is pending any more: only the idle timer is.
        assert_eq!(t.next_deadline(), Some(1_100 + IDLE_FALLBACK_MS));
        assert_eq!(t.poll(1_400), None);
    }

    #[test]
    fn the_speaker_starting_again_holds_the_answer() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("what is a closure"));
        t.on_event(1_050, Event::EndOfSpeech);
        assert_eq!(t.next_deadline(), Some(1_050 + END_GRACE_MS));
        t.on_event(1_100, Event::SpeechStarted);
        assert_eq!(t.next_deadline(), Some(1_100 + UNFINISHED_GRACE_MS));
        assert_eq!(t.poll(1_300), None);
        t.on_event(1_500, Event::words("what is a closure in rust"));
        t.on_event(1_600, Event::EndOfSpeech);
        match t.poll(1_800) {
            Some(Outcome::Ask { question, .. }) => {
                assert_eq!(question, "what is a closure in rust")
            }
            other => panic!("expected an answer to be asked, got {other:?}"),
        }
    }

    #[test]
    fn interim_words_alone_are_never_asked() {
        let mut t = tracker();
        t.on_event(1_000, Event::interim("what is"));
        assert_eq!(t.next_deadline(), None);
        assert!(t.current_verdict(1_000).is_none());
        assert_eq!(t.poll(10_000), None);
    }

    #[test]
    fn what_is_not_a_question_is_kept_as_context() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("let me share my screen"));
        t.on_event(1_100, Event::EndOfSpeech);
        match t.poll(1_300) {
            Some(Outcome::Skip { text, verdict, .. }) => {
                assert_eq!(text, "let me share my screen");
                assert!(!verdict.is_question);
            }
            other => panic!("expected the words to be skipped, got {other:?}"),
        }
        assert_eq!(t.context(), "let me share my screen");
        t.on_event(2_000, Event::words("what is a closure"));
        t.on_event(2_100, Event::EndOfSpeech);
        match t.poll(2_300) {
            Some(Outcome::Ask { question, .. }) => {
                assert_eq!(question, "let me share my screen\nwhat is a closure")
            }
            other => panic!("expected an answer to be asked, got {other:?}"),
        }
        assert_eq!(t.context(), "");
    }

    #[test]
    fn a_short_phrase_after_an_answer_is_a_follow_up() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("what is a closure"));
        t.on_event(1_100, Event::EndOfSpeech);
        assert!(t.poll(1_300).is_some());
        assert!(t.context_at(1_300).after_answer);
        // An acknowledgement in between does not end the lenient window.
        t.on_event(2_000, Event::words("okay good"));
        t.on_event(2_100, Event::EndOfSpeech);
        assert!(matches!(t.poll(2_300), Some(Outcome::Skip { .. })));
        t.on_event(5_000, Event::words("your notice period"));
        let verdict = t.current_verdict(5_000).expect("a verdict");
        assert!(verdict.is_question);
        t.on_event(5_100, Event::EndOfSpeech);
        match t.poll(5_300) {
            Some(Outcome::Ask { question, .. }) => {
                assert_eq!(question, "okay good\nyour notice period")
            }
            other => panic!("expected an answer to be asked, got {other:?}"),
        }
    }

    #[test]
    fn a_real_statement_ends_the_lenient_window() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("what is a closure"));
        t.on_event(1_100, Event::EndOfSpeech);
        assert!(t.poll(1_300).is_some());
        t.on_event(2_000, Event::words("let me share my screen"));
        t.on_event(2_100, Event::EndOfSpeech);
        assert!(matches!(t.poll(2_300), Some(Outcome::Skip { .. })));
        assert!(!t.context_at(2_300).after_answer);
        t.on_event(3_000, Event::words("your notice period"));
        let verdict = t.current_verdict(3_000).expect("a verdict");
        assert!(!verdict.is_question);
    }

    #[test]
    fn the_lenient_window_ends_after_thirty_seconds() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("what is a closure"));
        t.on_event(1_100, Event::EndOfSpeech);
        assert!(t.poll(1_300).is_some());
        assert!(t.context_at(1_300 + AFTER_ANSWER_MS - 1).after_answer);
        assert!(!t.context_at(1_300 + AFTER_ANSWER_MS).after_answer);
    }

    #[test]
    fn the_start_of_a_call_is_marked_as_such() {
        let t = tracker();
        assert!(t.context_at(0).early_in_call);
        assert!(t.context_at(EARLY_CALL_MS - 1).early_in_call);
        assert!(!t.context_at(EARLY_CALL_MS).early_in_call);
    }

    #[test]
    fn nothing_is_due_while_an_answer_is_being_written() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("what is a closure"));
        t.on_event(1_100, Event::EndOfSpeech);
        t.set_busy(true, 1_150);
        assert_eq!(t.next_deadline(), None);
        assert_eq!(t.poll(9_000), None);
        t.set_busy(false, 9_100);
        assert_eq!(t.next_deadline(), Some(9_100 + END_GRACE_MS));
        assert!(t.poll(9_300).is_some());
    }

    #[test]
    fn ctrl_zero_sends_the_words_on_screen() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("the next thing"));
        match t.on_event(
            1_200,
            Event::ManualSend {
                text: "the next thing",
            },
        ) {
            Some(Outcome::Ask {
                question, manual, ..
            }) => {
                assert_eq!(question, "the next thing");
                assert!(manual);
            }
            other => panic!("expected a manual send, got {other:?}"),
        }
        assert_eq!(t.text(), "");
        assert_eq!(t.next_deadline(), None);
    }

    #[test]
    fn ctrl_zero_with_nothing_on_screen_sends_the_context() {
        let mut t = tracker();
        t.on_event(1_000, Event::words("let me share my screen"));
        t.on_event(1_100, Event::EndOfSpeech);
        assert!(matches!(t.poll(1_300), Some(Outcome::Skip { .. })));
        match t.on_event(2_000, Event::ManualSend { text: "" }) {
            Some(Outcome::Ask { question, .. }) => {
                assert_eq!(question, "let me share my screen")
            }
            other => panic!("expected a manual send, got {other:?}"),
        }
        assert_eq!(t.context(), "");
    }

    #[test]
    fn ctrl_zero_with_nothing_to_send_does_nothing() {
        let mut t = tracker();
        let outcome = t.on_event(1_000, Event::ManualSend { text: "  " });
        assert_eq!(outcome, Some(Outcome::Nothing));
    }

    #[test]
    fn the_context_is_capped() {
        let mut t = tracker();
        let long = "x".repeat(CONTEXT_CHARS + 100);
        t.on_event(1_000, Event::words(&long));
        t.on_event(1_100, Event::EndOfSpeech);
        assert!(matches!(t.poll(1_300), Some(Outcome::Skip { .. })));
        assert_eq!(t.context().chars().count(), CONTEXT_CHARS);
    }

    #[test]
    fn nothing_is_due_before_a_call_starts() {
        let mut t = TurnTracker::new(Stub);
        t.on_event(1_000, Event::words("what is a closure"));
        t.on_event(1_100, Event::EndOfSpeech);
        assert_eq!(t.next_deadline(), None);
        assert_eq!(t.poll(9_000), None);
    }
}
