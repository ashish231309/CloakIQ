//! The transcript a session can be saved as.
//!
//! Ported from `src/lib/export.ts`. Times are local times, so the caller
//! says how to read the clock: on Windows that is the system time, in the
//! tests it is UTC.

use crate::store::{Mode, QAPair, TranscriptSegment};
use crate::text;

/// A local date and time, to the minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// What a saved transcript is made of.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranscriptExport {
    /// When the session started, in milliseconds since the Unix epoch.
    pub started_at: f64,
    pub duration_seconds: Option<f64>,
    pub company_name: Option<String>,
    pub position: Option<String>,
    pub transcript: Vec<TranscriptSegment>,
    pub qa: Vec<QAPair>,
    pub mode: Mode,
}

fn pad(number: u32) -> String {
    format!("{number:02}")
}

/// Reads the local clock. `ts` is in milliseconds since the Unix epoch.
pub trait Clock {
    fn local_time(&self, ts: f64) -> LocalTime;
}

impl<F: Fn(f64) -> LocalTime> Clock for F {
    fn local_time(&self, ts: f64) -> LocalTime {
        self(ts)
    }
}

/// `hh:mm` at `ts`.
pub fn clock_time(ts: f64, clock: &dyn Clock) -> String {
    let time = clock.local_time(ts);
    format!("{}:{}", pad(time.hour), pad(time.minute))
}

/// A length of time in words: `1h 2m 3s`, `2m 3s` or `3s`.
pub fn format_duration(seconds: Option<f64>) -> String {
    let seconds = seconds.unwrap_or(0.0);
    if seconds <= 0.0 {
        return String::from("—");
    }
    let h = (seconds / 3600.0).floor();
    let m = ((seconds % 3600.0) / 60.0).floor();
    let s = (seconds % 60.0).floor();
    if h > 0.0 {
        format!("{h}h {m}m {s}s")
    } else if m > 0.0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    }
}

/// Who asked a question: the other side when the app heard it, the user
/// when they typed it.
fn question_speaker(feature: &str, mode: Mode) -> &'static str {
    if feature == "ai-answer" {
        other_speaker(mode)
    } else {
        self_speaker(mode)
    }
}

fn other_speaker(mode: Mode) -> &'static str {
    match mode {
        Mode::Call => "Caller",
        Mode::Interview => "Interviewer",
    }
}

fn self_speaker(mode: Mode) -> &'static str {
    match mode {
        Mode::Call => "Callee",
        Mode::Interview => "You",
    }
}

/// The transcript as a text file.
pub fn build_transcript_text(input: &TranscriptExport, clock: &dyn Clock) -> String {
    let started = clock.local_time(input.started_at);
    let mut lines = vec![
        String::from("CloakIQ transcript"),
        format!(
            "Date: {}-{}-{} {}",
            started.year,
            pad(started.month),
            pad(started.day),
            clock_time(input.started_at, clock)
        ),
    ];
    let where_ = [input.company_name.as_deref(), input.position.as_deref()]
        .iter()
        .map(|part| text::trim(part.unwrap_or("")))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" — ");
    if !where_.is_empty() {
        let label = match input.mode {
            Mode::Call => "Call",
            Mode::Interview => "Interview",
        };
        lines.push(format!("{label}: {where_}"));
    }
    lines.push(format!(
        "Duration: {}",
        format_duration(input.duration_seconds)
    ));
    lines.push(String::new());

    // (when, order within that minute, text)
    let mut events: Vec<(f64, u8, String)> = Vec::new();
    for segment in &input.transcript {
        let said = text::trim(&segment.text);
        if said.is_empty() {
            continue;
        }
        events.push((
            segment.at,
            0,
            format!(
                "[{}] {}: {said}",
                clock_time(segment.at, clock),
                other_speaker(input.mode)
            ),
        ));
    }
    for pair in &input.qa {
        events.push((
            pair.timestamp,
            1,
            format!(
                "[{}] {}: {}",
                clock_time(pair.timestamp, clock),
                question_speaker(&pair.feature, input.mode),
                text::trim(&pair.question)
            ),
        ));
        events.push((
            pair.timestamp,
            2,
            format!(
                "[{}] AI: {}",
                clock_time(pair.timestamp, clock),
                text::trim(&pair.answer)
            ),
        ));
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    if events.is_empty() {
        lines.push(String::from("(Nothing was recorded in this session.)"));
    }
    lines.extend(events.into_iter().map(|(_, _, line)| line));
    lines.join("\n") + "\n"
}

/// The name the transcript is saved under.
pub fn transcript_file_name(
    started_at: f64,
    company_name: Option<&str>,
    clock: &dyn Clock,
) -> String {
    let started = clock.local_time(started_at);
    let stamp = format!(
        "{}-{}-{}-{}{}",
        started.year,
        pad(started.month),
        pad(started.day),
        pad(started.hour),
        pad(started.minute)
    );
    let mut slug = String::new();
    let mut in_gap = false;
    for c in company_name.unwrap_or("").to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
            in_gap = false;
        } else if !in_gap && !slug.is_empty() {
            slug.push('-');
            in_gap = true;
        }
    }
    let slug = slug.trim_matches('-');
    let slug: String = slug.chars().take(40).collect();
    if slug.is_empty() {
        format!("CloakIQ-transcript-{stamp}.txt")
    } else {
        format!("CloakIQ-transcript-{slug}-{stamp}.txt")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clock that reads every time as the same minute after 10:30 on
    /// 3 December 2026, shifted by the milliseconds given.
    fn utc(ts: f64) -> LocalTime {
        // 2026-12-03T10:30:00Z is 1796293800000 ms after the epoch.
        let minutes = ((ts - 1_796_293_800_000.0) / 60_000.0).floor() as i64;
        let total = 10 * 60 + 30 + minutes;
        LocalTime {
            year: 2026,
            month: 12,
            day: 3 + (total / (24 * 60)) as u32,
            hour: (total / 60 % 24) as u32,
            minute: (total % 60) as u32,
        }
    }

    fn pair(feature: &str, timestamp: f64, question: &str, answer: &str) -> QAPair {
        QAPair {
            id: None,
            question: question.to_string(),
            answer: answer.to_string(),
            feature: feature.to_string(),
            timestamp,
            latency: None,
            vote: None,
            marked: None,
        }
    }

    #[test]
    fn durations_are_shown_in_words() {
        assert_eq!(format_duration(None), "—");
        assert_eq!(format_duration(Some(0.0)), "—");
        assert_eq!(format_duration(Some(-3.0)), "—");
        assert_eq!(format_duration(Some(7.9)), "7s");
        assert_eq!(format_duration(Some(125.0)), "2m 5s");
        assert_eq!(format_duration(Some(3725.0)), "1h 2m 5s");
        assert_eq!(format_duration(Some(59.0)), "59s");
    }

    #[test]
    fn a_transcript_lists_what_was_said_and_answered() {
        let start = 1_796_293_800_000.0;
        let input = TranscriptExport {
            started_at: start,
            duration_seconds: Some(125.0),
            company_name: Some(" Acme ".to_string()),
            position: Some("Backend Engineer".to_string()),
            transcript: vec![
                TranscriptSegment {
                    at: start + 30_000.0,
                    text: "  why rust  ".to_string(),
                },
                TranscriptSegment {
                    at: start + 40_000.0,
                    text: "   ".to_string(),
                },
                TranscriptSegment {
                    at: start + 90_000.0,
                    text: "and why not".to_string(),
                },
            ],
            qa: vec![
                pair(
                    "ai-answer",
                    start + 45_000.0,
                    " why rust ",
                    " Because of safety. ",
                ),
                pair(
                    "follow-up",
                    start + 100_000.0,
                    "and why not",
                    "Because of the ecosystem.",
                ),
            ],
            mode: Mode::Interview,
        };
        let text = build_transcript_text(&input, &utc);
        assert_eq!(
            text,
            "CloakIQ transcript\n\
             Date: 2026-12-03 10:30\n\
             Interview: Acme — Backend Engineer\n\
             Duration: 2m 5s\n\
             \n\
             [10:30] Interviewer: why rust\n\
             [10:30] Interviewer: why rust\n\
             [10:30] AI: Because of safety.\n\
             [10:31] Interviewer: and why not\n\
             [10:31] You: and why not\n\
             [10:31] AI: Because of the ecosystem.\n"
        );
    }

    #[test]
    fn a_call_names_its_speakers_and_itself() {
        let start = 1_796_293_800_000.0;
        let input = TranscriptExport {
            started_at: start,
            duration_seconds: None,
            company_name: Some("Sam".to_string()),
            position: None,
            transcript: vec![TranscriptSegment {
                at: start,
                text: "hello".to_string(),
            }],
            qa: vec![pair("chat", start, "what now", "Say nothing.")],
            mode: Mode::Call,
        };
        let text = build_transcript_text(&input, &utc);
        assert!(text.contains("\nCall: Sam\nDuration: —\n"));
        assert!(text.contains("[10:30] Caller: hello\n"));
        assert!(text.contains("[10:30] Callee: what now\n[10:30] AI: Say nothing.\n"));
    }

    #[test]
    fn a_session_with_nothing_in_it_says_so() {
        let input = TranscriptExport {
            started_at: 1_796_293_800_000.0,
            ..TranscriptExport::default()
        };
        let text = build_transcript_text(&input, &utc);
        assert_eq!(
            text,
            "CloakIQ transcript\nDate: 2026-12-03 10:30\nDuration: —\n\n(Nothing was recorded in this session.)\n"
        );
    }

    #[test]
    fn file_names_carry_the_company_and_the_time() {
        let start = 1_796_293_800_000.0;
        assert_eq!(
            transcript_file_name(start, None, &utc),
            "CloakIQ-transcript-2026-12-03-1030.txt"
        );
        assert_eq!(
            transcript_file_name(start, Some(""), &utc),
            "CloakIQ-transcript-2026-12-03-1030.txt"
        );
        assert_eq!(
            transcript_file_name(start, Some("Acme Corp, Ltd."), &utc),
            "CloakIQ-transcript-acme-corp-ltd-2026-12-03-1030.txt"
        );
        assert_eq!(
            transcript_file_name(start, Some("-- Acme --"), &utc),
            "CloakIQ-transcript-acme-2026-12-03-1030.txt"
        );
        // Accents and other scripts have no place in a file name.
        assert_eq!(
            transcript_file_name(start, Some("Café 東京"), &utc),
            "CloakIQ-transcript-caf-2026-12-03-1030.txt"
        );
        let long = "a".repeat(60);
        assert_eq!(
            transcript_file_name(start, Some(&long), &utc),
            format!("CloakIQ-transcript-{}-2026-12-03-1030.txt", "a".repeat(40))
        );
        assert_eq!(
            transcript_file_name(start + 3_600_000.0, None, &utc),
            "CloakIQ-transcript-2026-12-03-1130.txt"
        );
    }
}
