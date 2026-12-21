//! The notes written after a call, from its transcript.
//!
//! Ported from `src/lib/notes.ts`. Sending the prompt is the AI layer's job;
//! this is what the prompt says and how the answer is tidied.

use crate::store::{Mode, TranscriptSegment};
use crate::text;

/// A call is only worth notes once this many words were said.
pub const NOTES_MIN_WORDS: usize = 20;
/// How much of a long transcript is sent.
pub const NOTES_MAX_CHARS: usize = 6000;
/// How much of the answer is kept.
pub const NOTES_MAX_LENGTH: usize = 8000;

const INTERVIEW_SECTIONS: [(&str, &str); 5] = [
    ("Summary", "Two or three sentences on what the call covered."),
    (
        "Questions asked",
        "A numbered list of the questions the interviewer asked. Paraphrase closely and keep the wording where it matters.",
    ),
    (
        "How you answered",
        "For each question that was answered, one line on what the candidate said. Write \"not answered\" where they did not answer.",
    ),
    (
        "Follow-ups",
        "What to send, study or prepare before the next round — or \"None\".",
    ),
    (
        "What to improve",
        "Two or three specific, actionable points. No praise, no filler.",
    ),
];

const CALL_SECTIONS: [(&str, &str); 5] = [
    (
        "Summary",
        "Two or three sentences on what the call was about.",
    ),
    (
        "Key points",
        "The main points raised, as a short bullet list.",
    ),
    ("Decisions", "What was agreed — or \"None\"."),
    ("Action items", "Who does what next — or \"None\"."),
    (
        "What to improve",
        "Two or three specific, actionable points for the next call. No praise, no filler.",
    ),
];

/// How many words `text` has.
pub fn count_words(text: &str) -> usize {
    text::words(text::trim(text)).count()
}

/// How many words were said in a transcript.
pub fn transcript_word_count(segments: &[TranscriptSegment]) -> usize {
    segments
        .iter()
        .map(|segment| count_words(&segment.text))
        .sum()
}

/// Whether a transcript is long enough for notes.
pub fn wants_notes(segments: &[TranscriptSegment]) -> bool {
    transcript_word_count(segments) >= NOTES_MIN_WORDS
}

/// Milliseconds as `mm:ss`, counting from the first segment.
fn clock(ms: f64) -> String {
    let total = ((ms / 1000.0).floor() as i64).max(0);
    format!("{:02}:{:02}", total / 60, total % 60)
}

fn transcript_lines(segments: &[TranscriptSegment]) -> Vec<String> {
    let start = segments.first().map_or(0.0, |segment| segment.at);
    segments
        .iter()
        .map(|segment| (segment.at - start, text::trim(&segment.text)))
        .filter(|(_, said)| !said.is_empty())
        .map(|(at, said)| format!("[{}] {said}", clock(at)))
        .collect()
}

/// The transcript as the model is shown it. A long one keeps its beginning
/// and its end, with a note where the middle was left out.
pub fn transcript_text(segments: &[TranscriptSegment], max_chars: usize) -> String {
    let lines = transcript_lines(segments);
    let full = lines.join("\n");
    if text::utf16_len(&full) <= max_chars {
        return full;
    }
    let marker = "[… middle of the call omitted …]";
    let budget = max_chars.saturating_sub(text::utf16_len(marker) + 2);
    let head_budget = (budget as f64 * 0.4).floor() as usize;
    let tail_budget = budget - head_budget;

    let mut head: Vec<&String> = Vec::new();
    let mut used = 0;
    for line in &lines {
        let add = text::utf16_len(line) + usize::from(!head.is_empty());
        if used + add > head_budget {
            break;
        }
        head.push(line);
        used += add;
    }

    let mut tail: Vec<&String> = Vec::new();
    used = 0;
    for line in lines[head.len()..].iter().rev() {
        let add = text::utf16_len(line) + usize::from(!tail.is_empty());
        if used + add > tail_budget {
            break;
        }
        tail.insert(0, line);
        used += add;
    }

    if head.is_empty() && tail.is_empty() {
        // Not even one line fits on either side: cut the text itself.
        return format!(
            "{}\n{marker}\n{}",
            text::utf16_slice(&full, 0, head_budget),
            text::utf16_slice(
                &full,
                text::utf16_len(&full).saturating_sub(tail_budget),
                text::utf16_len(&full)
            )
        );
    }
    let mut out: Vec<&str> = head.iter().map(|line| line.as_str()).collect();
    out.push(marker);
    out.extend(tail.iter().map(|line| line.as_str()));
    out.join("\n")
}

/// The sections the notes are asked for.
pub fn notes_sections(mode: Mode) -> &'static [(&'static str, &'static str)] {
    match mode {
        Mode::Call => &CALL_SECTIONS,
        Mode::Interview => &INTERVIEW_SECTIONS,
    }
}

/// The prompt that asks for the notes.
pub fn build_notes_prompt(transcript: &str, mode: Mode) -> String {
    let kind = match mode {
        Mode::Call => "a regular call",
        Mode::Interview => "a job interview",
    };
    let sections = notes_sections(mode)
        .iter()
        .map(|(title, hint)| format!("## {title}\n{hint}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!(
        "You are writing private notes for the user after {kind}. Use ONLY the transcript below. It comes from speech-to-text, so names and technical terms may be misheard — never invent details that are not in it.\n\nWrite markdown with exactly these sections, in this order, each as a \"## \" heading:\n\n{sections}\n\nKeep the whole thing under 350 words. Add no other section and no preamble.\n\nTRANSCRIPT\n{transcript}"
    )
}

/// Tidies what the model returned: takes off a code fence, closes up blank
/// lines and cuts anything past the limit.
pub fn clean_notes(raw: &str) -> String {
    let mut text = text::trim(raw);
    if let Some(inner) = strip_fence(text) {
        text = text::trim(inner);
    }
    let mut out = String::with_capacity(text.len());
    let mut newlines = 0;
    for c in text.chars() {
        if c == '\n' {
            newlines += 1;
            if newlines <= 2 {
                out.push('\n');
            }
        } else {
            newlines = 0;
            out.push(c);
        }
    }
    let text = text::trim(&out);
    if text::utf16_len(text) > NOTES_MAX_LENGTH {
        let mut cut = text::trim_end(&text::utf16_slice(text, 0, NOTES_MAX_LENGTH)).to_string();
        cut.push('…');
        cut
    } else {
        text.to_string()
    }
}

/// The text inside a ```markdown ... ``` fence that wraps the whole answer.
fn strip_fence(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("```")?;
    let rest = if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case("markdown") {
        &rest[8..]
    } else if rest.len() >= 2 && rest[..2].eq_ignore_ascii_case("md") {
        &rest[2..]
    } else {
        rest
    };
    // Then comes whitespace and a line break: everything up to the last
    // line break in the run of whitespace.
    let blank = rest.len() - rest.trim_start_matches(text::is_space).len();
    let rest = &rest[rest[..blank].rfind('\n')? + 1..];
    let rest = rest.trim_end_matches(text::is_space);
    let rest = rest.strip_suffix("```")?;
    rest.strip_suffix('\n')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(at: f64, text: impl Into<String>) -> TranscriptSegment {
        TranscriptSegment {
            at,
            text: text.into(),
        }
    }

    #[test]
    fn words_are_counted_the_way_the_transcript_shows_them() {
        assert_eq!(count_words(""), 0);
        assert_eq!(count_words("   "), 0);
        assert_eq!(count_words("one two  three\nfour"), 4);
        let segments = vec![segment(0.0, "hello there"), segment(1.0, "  ")];
        assert_eq!(transcript_word_count(&segments), 2);
        assert!(!wants_notes(&segments));
        let said: Vec<TranscriptSegment> = (0..5)
            .map(|n| segment(f64::from(n), "one two three four"))
            .collect();
        assert_eq!(transcript_word_count(&said), 20);
        assert!(wants_notes(&said));
    }

    #[test]
    fn a_short_transcript_is_sent_whole() {
        let segments = vec![
            segment(1_000.0, "  hello  "),
            segment(65_000.0, "how are you"),
            segment(66_000.0, "   "),
        ];
        assert_eq!(
            transcript_text(&segments, NOTES_MAX_CHARS),
            "[00:00] hello\n[01:04] how are you"
        );
        assert_eq!(transcript_text(&[], NOTES_MAX_CHARS), "");
        // A segment before the first one never shows a negative time.
        assert_eq!(transcript_text(&[segment(-5_000.0, "x")], 100), "[00:00] x");
    }

    #[test]
    fn a_long_transcript_keeps_its_head_and_its_tail() {
        let segments: Vec<TranscriptSegment> = (0..400)
            .map(|n| {
                segment(
                    f64::from(n) * 1_000.0,
                    format!("line number {n} of the call"),
                )
            })
            .collect();
        let text = transcript_text(&segments, 600);
        assert!(text::utf16_len(&text) <= 600);
        assert!(text.starts_with("[00:00] line number 0 of the call\n"));
        assert!(text.ends_with("[06:39] line number 399 of the call"));
        assert!(text.contains("\n[… middle of the call omitted …]\n"));
        // The marker appears once.
        assert_eq!(text.matches("[… middle of the call omitted …]").count(), 1);
    }

    #[test]
    fn a_transcript_with_one_huge_line_is_still_cut() {
        let segments = vec![segment(0.0, "word ".repeat(200))];
        let text = transcript_text(&segments, 200);
        assert!(text::utf16_len(&text) <= 200);
        assert!(text.contains("[… middle of the call omitted …]"));
        assert!(text.starts_with("[00:00] word word"));
        assert!(text.trim_end().ends_with("word"));
    }

    #[test]
    fn the_prompt_asks_for_the_sections_of_the_mode() {
        let interview = build_notes_prompt("T", Mode::Interview);
        assert!(interview.starts_with(
            "You are writing private notes for the user after a job interview. Use ONLY the transcript below."
        ));
        assert!(interview.contains(
            "\n\n## Summary\nTwo or three sentences on what the call covered.\n\n## Questions asked\n"
        ));
        assert!(interview.contains("\n\n## How you answered\n"));
        assert!(interview.ends_with(
            "\n\nKeep the whole thing under 350 words. Add no other section and no preamble.\n\nTRANSCRIPT\nT"
        ));

        let call = build_notes_prompt("T", Mode::Call);
        assert!(
            call.starts_with("You are writing private notes for the user after a regular call.")
        );
        assert!(
            call.contains("\n\n## Decisions\nWhat was agreed — or \"None\".\n\n## Action items\n")
        );
        assert!(!call.contains("Questions asked"));
    }

    #[test]
    fn notes_come_back_tidy() {
        assert_eq!(
            clean_notes("  ## Summary\nA call.  "),
            "## Summary\nA call."
        );
        assert_eq!(
            clean_notes("```markdown\n## Summary\nA call.\n```"),
            "## Summary\nA call."
        );
        assert_eq!(
            clean_notes("```md\n## Summary\nA call.\n```\n"),
            "## Summary\nA call."
        );
        assert_eq!(
            clean_notes("```\n## Summary\nA call.\n```"),
            "## Summary\nA call."
        );
        assert_eq!(clean_notes("```MARKDOWN\nx\n```"), "x");
        // A fence that does not wrap everything is left alone.
        assert_eq!(
            clean_notes("```\n## Summary\n```\nmore"),
            "```\n## Summary\n```\nmore"
        );
        assert_eq!(clean_notes("```js\ncode\n```"), "```js\ncode\n```");
        assert_eq!(clean_notes("```markdownx\ny\n```"), "```markdownx\ny\n```");
        assert_eq!(clean_notes("a\n\n\n\n\nb"), "a\n\nb");
        assert_eq!(clean_notes(""), "");
    }

    #[test]
    fn very_long_notes_are_cut() {
        let long = "word ".repeat(3000);
        let notes = clean_notes(&long);
        assert!(text::utf16_len(&notes) <= NOTES_MAX_LENGTH + 1);
        assert!(notes.ends_with('…'));
        assert!(!notes.ends_with(" …"));
    }
}
