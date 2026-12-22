//! What the speech engine says, and what the app makes of it.
//!
//! This is the message handling of `ws.onmessage` in
//! `src/hooks/useInterviewAudio.ts`, without the socket: the finalised words
//! and the words still being spoken are kept apart, every finalised stretch
//! becomes a transcript segment, and the engine's own "the speaker has
//! stopped" and "the speaker has started again" signals are counted.

use cloakiq_core::json::{self, Value};
use cloakiq_core::store::TranscriptSegment;
use cloakiq_core::text;

/// How many finalised segments of speech are kept for one session.
pub const TRANSCRIPT_LIMIT: usize = 400;

/// What the engine reported about the words of the current utterance.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpeechMeta {
    /// Average confidence of the finalised words, 0..1; `None` when
    /// unknown.
    pub confidence: Option<f64>,
    /// How many finalised words the average is over.
    pub words: usize,
}

/// What one message from the engine changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// Nothing: a signal, an empty result or a message that is not JSON.
    Ignored,
    /// Words that are still being spoken.
    Partial,
    /// Words the engine has finalised.
    Final,
}

/// The words of the current utterance and the transcript of the session.
#[derive(Debug, Clone, Default)]
pub struct Transcript {
    /// The finalised words of the current utterance.
    accumulated: String,
    /// The latest interim result.
    partial: String,
    /// Every finalised stretch of speech with the time it arrived.
    pub segments: Vec<TranscriptSegment>,
    /// What the engine thinks of the words of the current utterance.
    pub meta: SpeechMeta,
    confidence_sum: f64,
    confidence_count: usize,
    /// How often the engine has said the speaker stopped.
    pub end_of_speech: u64,
    /// How often the engine has said the speaker started again.
    pub speech_started: u64,
}

impl Transcript {
    pub fn new() -> Transcript {
        Transcript::default()
    }

    /// The finalised words of the current utterance.
    pub fn final_text(&self) -> &str {
        &self.accumulated
    }

    /// The words the engine has not finalised yet.
    pub fn partial(&self) -> &str {
        &self.partial
    }

    /// What the user sees: the finalised words and, after them, the words
    /// still being spoken.
    pub fn visible(&self) -> String {
        if self.partial.is_empty() {
            self.accumulated.clone()
        } else if self.accumulated.is_empty() {
            self.partial.clone()
        } else {
            format!("{} {}", self.accumulated, self.partial)
        }
    }

    /// Takes the live words away and starts a new utterance. The transcript
    /// of the session stays: it belongs to the session, not to one
    /// utterance. This is what a reconnect and a new call do.
    pub fn reset_utterance(&mut self) {
        self.accumulated.clear();
        self.partial.clear();
        self.confidence_sum = 0.0;
        self.confidence_count = 0;
        self.meta = SpeechMeta::default();
    }

    /// What stopping a call does: the live words go, the counters of the
    /// engine's signals start again, the transcript stays.
    pub fn stop(&mut self) {
        self.reset_utterance();
        self.end_of_speech = 0;
        self.speech_started = 0;
    }

    /// Reads one message from the engine. `now` is the time in milliseconds
    /// since the epoch, as `Date.now()` gives it, for the segment.
    pub fn feed(&mut self, message: &str, now: f64) -> Heard {
        let Ok(data) = json::parse(message) else {
            return Heard::Ignored;
        };
        match data.get("type").and_then(Value::as_str) {
            Some("UtteranceEnd") => {
                self.end_of_speech += 1;
                return Heard::Ignored;
            }
            Some("SpeechStarted") => {
                self.speech_started += 1;
                return Heard::Ignored;
            }
            Some("SpeechEnded") => return Heard::Ignored,
            _ => {}
        }
        let Some(alternative) = data
            .get("channel")
            .and_then(|channel| channel.get("alternatives"))
            .and_then(Value::as_array)
            .and_then(|alternatives| alternatives.first())
        else {
            return Heard::Ignored;
        };
        let Some(raw) = alternative.get("transcript").and_then(Value::as_str) else {
            return Heard::Ignored;
        };
        if text::trim(raw).is_empty() {
            return Heard::Ignored;
        }
        let transcript = sanitize(raw);
        if transcript.is_empty() {
            return Heard::Ignored;
        }

        let heard = if truthy(data.get("is_final")) {
            if !self.accumulated.is_empty() {
                self.accumulated.push(' ');
            }
            self.accumulated.push_str(&transcript);
            // The engine's own confidence in these words, averaged over the
            // utterance so far.
            if let Some(words) = alternative.get("words").and_then(Value::as_array) {
                for word in words {
                    if let Some(confidence) = word.get("confidence").and_then(Value::as_f64) {
                        self.confidence_sum += confidence;
                        self.confidence_count += 1;
                    }
                }
            }
            self.meta = SpeechMeta {
                confidence: (self.confidence_count > 0)
                    .then(|| self.confidence_sum / self.confidence_count as f64),
                words: self.confidence_count,
            };
            let trimmed = text::trim(&transcript);
            if !trimmed.is_empty() {
                self.segments.push(TranscriptSegment {
                    at: now,
                    text: trimmed.to_string(),
                });
                if self.segments.len() > TRANSCRIPT_LIMIT {
                    let excess = self.segments.len() - TRANSCRIPT_LIMIT;
                    self.segments.drain(..excess);
                }
            }
            self.partial.clear();
            Heard::Final
        } else {
            self.partial = transcript;
            Heard::Partial
        };
        // `speech_final` marks the end of an utterance as the engine sees
        // it.
        if truthy(data.get("speech_final")) {
            self.end_of_speech += 1;
        }
        heard
    }
}

/// Whether JavaScript would treat the value as true.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(number)) => *number != 0.0 && !number.is_nan(),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Bool(true)) | Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

/// `sanitizeText` in `useInterviewAudio.ts`: anything between `<` and `>`
/// goes, so do the control characters a transcript should not carry, and
/// what is left is trimmed.
pub fn sanitize(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        match rest[open + 1..].find('>') {
            Some(close) => {
                stripped.push_str(&rest[..open]);
                rest = &rest[open + 1 + close + 1..];
            }
            // No `>` anywhere after this `<`, so nothing later can match.
            None => break,
        }
    }
    stripped.push_str(rest);
    let cleaned: String = stripped
        .chars()
        .filter(|c| !matches!(*c, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'))
        .collect();
    text::trim(&cleaned).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(transcript: &str, is_final: bool, speech_final: bool) -> String {
        format!(
            "{{\"type\":\"Results\",\"channel\":{{\"alternatives\":[{{\"transcript\":\"{transcript}\",\"words\":[{{\"confidence\":0.9}},{{\"confidence\":0.7}}]}}]}},\"is_final\":{is_final},\"speech_final\":{speech_final}}}"
        )
    }

    #[test]
    fn interim_words_are_kept_apart_from_finalised_words() {
        let mut transcript = Transcript::new();
        assert_eq!(
            transcript.feed(&result("what", false, false), 1.0),
            Heard::Partial
        );
        assert_eq!(transcript.final_text(), "");
        assert_eq!(transcript.partial(), "what");
        assert_eq!(transcript.visible(), "what");

        assert_eq!(
            transcript.feed(&result("what is", false, false), 2.0),
            Heard::Partial
        );
        assert_eq!(transcript.partial(), "what is");

        assert_eq!(
            transcript.feed(&result("what is a", true, false), 3.0),
            Heard::Final
        );
        assert_eq!(transcript.final_text(), "what is a");
        assert_eq!(transcript.partial(), "");
        assert_eq!(transcript.visible(), "what is a");

        assert_eq!(
            transcript.feed(&result("binary tree", false, false), 4.0),
            Heard::Partial
        );
        assert_eq!(transcript.visible(), "what is a binary tree");
        // The interim words are not a segment of the transcript.
        assert_eq!(transcript.segments.len(), 1);
        assert_eq!(transcript.segments[0].text, "what is a");
        assert_eq!(transcript.segments[0].at, 3.0);
    }

    #[test]
    fn finalised_words_join_with_one_space() {
        let mut transcript = Transcript::new();
        transcript.feed(&result("first", true, false), 1.0);
        transcript.feed(&result("second", true, false), 2.0);
        transcript.feed(&result("third", true, true), 3.0);
        assert_eq!(transcript.final_text(), "first second third");
        assert_eq!(transcript.segments.len(), 3);
    }

    #[test]
    fn the_engines_signals_are_counted() {
        let mut transcript = Transcript::new();
        assert_eq!(
            transcript.feed("{\"type\":\"UtteranceEnd\"}", 1.0),
            Heard::Ignored
        );
        assert_eq!(
            transcript.feed("{\"type\":\"SpeechStarted\"}", 2.0),
            Heard::Ignored
        );
        assert_eq!(
            transcript.feed("{\"type\":\"SpeechEnded\"}", 3.0),
            Heard::Ignored
        );
        assert_eq!(transcript.end_of_speech, 1);
        assert_eq!(transcript.speech_started, 1);
        assert!(transcript.segments.is_empty());

        transcript.feed(&result("done", true, true), 4.0);
        assert_eq!(transcript.end_of_speech, 2);
        // A result that says nothing does not count as the end of speech.
        transcript.feed(&result("", true, true), 5.0);
        assert_eq!(transcript.end_of_speech, 2);
        assert_eq!(transcript.final_text(), "done");
    }

    #[test]
    fn confidence_is_averaged_over_the_utterance() {
        let mut transcript = Transcript::new();
        transcript.feed(&result("one", true, false), 1.0);
        assert_eq!(transcript.meta.words, 2);
        assert_eq!(transcript.meta.confidence, Some(0.8));
        transcript.feed(&result("two", true, false), 2.0);
        assert_eq!(transcript.meta.words, 4);
        assert_eq!(transcript.meta.confidence, Some(0.8));
        // A result without words leaves the average where it was.
        transcript.feed(
            "{\"channel\":{\"alternatives\":[{\"transcript\":\"three\"}]},\"is_final\":true}",
            3.0,
        );
        assert_eq!(transcript.meta.words, 4);

        transcript.reset_utterance();
        assert_eq!(transcript.meta, SpeechMeta::default());
        assert_eq!(transcript.meta.confidence, None);
    }

    #[test]
    fn nothing_is_made_of_a_message_that_is_not_a_result() {
        let mut transcript = Transcript::new();
        for message in [
            "not json",
            "{}",
            "{\"channel\":{}}",
            "{\"channel\":{\"alternatives\":[]}}",
            "{\"channel\":{\"alternatives\":[{}]}}",
            "{\"channel\":{\"alternatives\":[{\"transcript\":42}]}}",
            "{\"channel\":{\"alternatives\":[{\"transcript\":\"   \"}]}}",
            "{\"channel\":{\"alternatives\":[{\"transcript\":\"<b></b>\"}]}}",
        ] {
            assert_eq!(transcript.feed(message, 1.0), Heard::Ignored, "{message}");
        }
        assert_eq!(transcript.visible(), "");
        assert!(transcript.segments.is_empty());
    }

    #[test]
    fn the_transcript_keeps_the_most_recent_segments() {
        let mut transcript = Transcript::new();
        for index in 0..(TRANSCRIPT_LIMIT + 5) {
            transcript.feed(&result(&format!("s{index}"), true, false), index as f64);
        }
        assert_eq!(transcript.segments.len(), TRANSCRIPT_LIMIT);
        assert_eq!(transcript.segments[0].text, "s5");
        assert_eq!(
            transcript.segments[TRANSCRIPT_LIMIT - 1].text,
            format!("s{}", TRANSCRIPT_LIMIT + 4)
        );
    }

    #[test]
    fn a_new_utterance_starts_with_no_live_words_and_the_same_transcript() {
        let mut transcript = Transcript::new();
        transcript.feed(&result("kept", true, false), 1.0);
        transcript.feed(&result("going", false, false), 2.0);
        transcript.reset_utterance();
        assert_eq!(transcript.visible(), "");
        assert_eq!(transcript.segments.len(), 1);

        transcript.feed(&result("kept", true, false), 3.0);
        transcript.feed("{\"type\":\"UtteranceEnd\"}", 4.0);
        transcript.stop();
        assert_eq!(transcript.visible(), "");
        assert_eq!(transcript.end_of_speech, 0);
        assert_eq!(transcript.speech_started, 0);
        assert_eq!(transcript.segments.len(), 2);
    }

    #[test]
    fn markup_and_control_characters_are_taken_out_of_the_words() {
        assert_eq!(sanitize("  <b>hello</b> world  "), "hello world");
        assert_eq!(sanitize("a < b > c"), "a  c");
        assert_eq!(sanitize("a < b"), "a < b");
        assert_eq!(sanitize("<script>alert(1)</script>hi"), "alert(1)hi");
        assert_eq!(sanitize("a\u{0}b\u{7}c\u{1f}d"), "abcd");
        // Tabs and line breaks are kept.
        assert_eq!(sanitize("a\tb\nc\rd"), "a\tb\nc\rd");
        // From the first `<` to the first `>` after it, as the regular
        // expression matches it.
        assert_eq!(sanitize("<<b>"), "");
        assert_eq!(sanitize("a<b>c<d"), "ac<d");
    }
}
