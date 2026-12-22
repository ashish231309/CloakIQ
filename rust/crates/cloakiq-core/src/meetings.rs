//! Noticing when a meeting app starts a call.
//!
//! Ported from `electron/meetingDetect.ts`. Windows only in the app: every
//! five seconds it runs `tasklist /FO CSV /V /NH` and looks at the process
//! names and window titles in the output. That is a process listing, not a
//! capture: it never touches the screen and tells nothing about what is on
//! it, so it cannot make the overlay visible in a share.
//!
//! Browsers are deliberately not watched. Telling a Google Meet tab from
//! any other browser window needs title matching that is too easy to get
//! wrong, so that is left for a later version.
//!
//! The detector only reports changes. What to do about a meeting is decided
//! by the interface.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use crate::regex::Regex;
use crate::text;

/// How often the list of processes is read.
pub const INTERVAL: Duration = Duration::from_millis(5_000);

/// How long a listing may take before the round is skipped.
pub const LISTING_TIMEOUT: Duration = Duration::from_millis(4_000);

/// One meeting app: what it is called, the process that has to be running,
/// and the window title that has to match as well, when the process alone
/// is not enough.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: &'static str,
    pub name: &'static str,
    process: Regex,
    title: Option<Regex>,
}

impl Rule {
    /// Whether a process and a window title are this app in a call.
    pub fn matches(&self, image: &str, title: &str) -> bool {
        self.process.is_match(image)
            && self
                .title
                .as_ref()
                .is_none_or(|pattern| pattern.is_match(title))
    }
}

/// The rules, as they are written in the Electron app: the identifier, the
/// name, the pattern for the process and the pattern for the title. Every
/// pattern is used with the `i` flag.
pub const RULE_PATTERNS: [(&str, &str, &str, Option<&str>); 8] = [
    ("zoom", "Zoom", r"^zoom\.exe$", Some("zoom meeting")),
    (
        "teams",
        "Microsoft Teams",
        r"^(?:ms-teams|teams)\.exe$",
        Some(r"teams[\s\S]*\b(?:meeting|call)\b|\b(?:meeting|call)\b[\s\S]*teams"),
    ),
    (
        "webex",
        "Webex",
        r"^(?:webex|ciscowebexstart|atmgr)\.exe$",
        None,
    ),
    ("slack", "Slack", r"^slack\.exe$", Some("huddle")),
    ("discord", "Discord", r"^discord\.exe$", None),
    ("whatsapp", "WhatsApp", r"^whatsapp\.exe$", None),
    ("lark", "Lark", r"^(?:lark|feishu)\.exe$", None),
    ("chime", "Amazon Chime", r"^chime\.exe$", None),
];

/// The rules, compiled. They are constants, so they compile.
pub fn rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        RULE_PATTERNS
            .iter()
            .map(|(id, name, process, title)| Rule {
                id,
                name,
                process: Regex::new(process, true)
                    .unwrap_or_else(|error| panic!("the rule for {id}: {error}")),
                title: title.map(|pattern| {
                    Regex::new(pattern, true)
                        .unwrap_or_else(|error| panic!("the rule for {id}: {error}"))
                }),
            })
            .collect()
    })
}

/// A meeting app that looks like it is in a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingApp {
    pub id: String,
    pub name: String,
    /// The image name that matched.
    pub process: String,
    /// The window title that matched, when the rule needed one.
    pub title: String,
}

/// One line of `tasklist /FO CSV /V /NH`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    pub image: String,
    pub title: String,
}

/// One CSV line, with the doubled quotes `tasklist` uses for a literal
/// quote.
pub fn parse_csv_line(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        if quoted {
            if ch == '"' {
                if chars.get(at + 1) == Some(&'"') {
                    current.push('"');
                    at += 1;
                } else {
                    quoted = false;
                }
            } else {
                current.push(ch);
            }
        } else if ch == '"' {
            quoted = true;
        } else if ch == ',' {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
        at += 1;
    }
    fields.push(current);
    fields
}

/// Parses `tasklist /FO CSV /V /NH` output. The image name is the first
/// column and the window title is the last one ("N/A" for a process with no
/// window).
pub fn parse_tasklist_csv(csv: &str) -> Vec<TaskRow> {
    let mut rows = Vec::new();
    for line in csv.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if text::trim(line).is_empty() {
            continue;
        }
        let fields = parse_csv_line(line);
        let image = text::trim(fields.first().map_or("", String::as_str));
        if image.is_empty() {
            continue;
        }
        let title = text::trim(fields.last().map_or("", String::as_str));
        rows.push(TaskRow {
            image: image.to_string(),
            title: title.to_string(),
        });
    }
    rows
}

/// The meeting apps that look like they are in a call right now, at most
/// one per app, in the order they were first seen.
pub fn detect_meetings(rows: &[TaskRow]) -> Vec<MeetingApp> {
    let mut found: Vec<MeetingApp> = Vec::new();
    for row in rows {
        for rule in rules() {
            if found.iter().any(|app| app.id == rule.id) {
                continue;
            }
            if !rule.matches(&row.image, &row.title) {
                continue;
            }
            found.push(MeetingApp {
                id: rule.id.to_string(),
                name: rule.name.to_string(),
                process: row.image.clone(),
                title: row.title.clone(),
            });
        }
    }
    found
}

/// The set of apps in a call, as one string: what a change is judged by.
fn signature(apps: &[MeetingApp]) -> String {
    let mut ids: Vec<&str> = apps.iter().map(|app| app.id.as_str()).collect();
    ids.sort_unstable();
    ids.join("|")
}

/// Something that lists the processes, as `tasklist /FO CSV /V /NH` does.
pub trait Runner: Send + 'static {
    /// The listing, or why there is none.
    fn run(&mut self) -> Result<String, String>;
}

impl<F: FnMut() -> Result<String, String> + Send + 'static> Runner for F {
    fn run(&mut self) -> Result<String, String> {
        self()
    }
}

/// What one round of the detector did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The apps in a call are not what they were; they are in the call.
    Changed,
    /// The apps in a call are what they were.
    Unchanged,
    /// A listing from an earlier round is still running; this round is
    /// skipped.
    Busy,
    /// The listing took too long; this round is skipped, and the listing is
    /// still running.
    TimedOut,
    /// There is no listing to read.
    Failed(String),
}

/// Reads the list of processes every few seconds and reports when the
/// meeting apps in a call change.
pub struct Detector<R: Runner> {
    /// The runner, except while a listing is running on its own thread.
    runner: Option<R>,
    /// The listing that is running, if one is.
    listing: Option<Receiver<(R, Result<String, String>)>>,
    previous: String,
    interval: Duration,
    timeout: Duration,
}

impl<R: Runner> Detector<R> {
    pub fn new(runner: R) -> Detector<R> {
        Detector::with_timing(runner, INTERVAL, LISTING_TIMEOUT)
    }

    pub fn with_timing(runner: R, interval: Duration, timeout: Duration) -> Detector<R> {
        Detector {
            runner: Some(runner),
            listing: None,
            previous: String::new(),
            interval,
            timeout,
        }
    }

    /// One round. A listing runs on a thread of its own, so that one which
    /// hangs cannot hold up the caller: the round waits for it up to the
    /// timeout, and a later round takes its result when it has come.
    /// Polls never overlap.
    pub fn poll(&mut self, on_change: &mut dyn FnMut(&[MeetingApp])) -> Outcome {
        if let Some(listing) = &self.listing {
            return match listing.try_recv() {
                Ok((runner, output)) => {
                    self.runner = Some(runner);
                    self.listing = None;
                    self.report(output, on_change)
                }
                Err(TryRecvError::Empty) => Outcome::Busy,
                Err(TryRecvError::Disconnected) => {
                    // The listing panicked; there is no runner to go on with.
                    self.listing = None;
                    Outcome::Failed(String::from("the process listing failed"))
                }
            };
        }
        let Some(mut runner) = self.runner.take() else {
            return Outcome::Failed(String::from("the process listing failed"));
        };
        let (sender, listing) = channel();
        thread::spawn(move || {
            let output = runner.run();
            let _ = sender.send((runner, output));
        });
        match listing.recv_timeout(self.timeout) {
            Ok((runner, output)) => {
                self.runner = Some(runner);
                self.report(output, on_change)
            }
            Err(RecvTimeoutError::Timeout) => {
                self.listing = Some(listing);
                Outcome::TimedOut
            }
            Err(RecvTimeoutError::Disconnected) => {
                Outcome::Failed(String::from("the process listing failed"))
            }
        }
    }

    fn report(
        &mut self,
        output: Result<String, String>,
        on_change: &mut dyn FnMut(&[MeetingApp]),
    ) -> Outcome {
        let output = match output {
            Ok(output) => output,
            Err(error) => return Outcome::Failed(error),
        };
        let apps = detect_meetings(&parse_tasklist_csv(&output));
        let signature = signature(&apps);
        if signature == self.previous {
            return Outcome::Unchanged;
        }
        self.previous = signature;
        on_change(&apps);
        Outcome::Changed
    }

    /// Polls until `stop` is set, waiting the interval between rounds. The
    /// first round is at once.
    pub fn watch(&mut self, stop: &AtomicBool, on_change: &mut dyn FnMut(&[MeetingApp])) {
        while !stop.load(Ordering::Relaxed) {
            let started = Instant::now();
            self.poll(on_change);
            while started.elapsed() < self.interval && !stop.load(Ordering::Relaxed) {
                let left = self.interval.saturating_sub(started.elapsed());
                thread::sleep(left.min(Duration::from_millis(100)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Mutex};

    fn row(image: &str, title: &str) -> TaskRow {
        TaskRow {
            image: image.to_string(),
            title: title.to_string(),
        }
    }

    fn ids(apps: &[MeetingApp]) -> Vec<&str> {
        apps.iter().map(|app| app.id.as_str()).collect()
    }

    #[test]
    fn every_rule_is_the_one_the_electron_app_writes() {
        let all = rules();
        assert_eq!(all.len(), 8);
        let written: Vec<(&str, &str, &str, Option<&str>)> = all
            .iter()
            .map(|rule| {
                (
                    rule.id,
                    rule.name,
                    RULE_PATTERNS
                        .iter()
                        .find(|(id, ..)| *id == rule.id)
                        .map(|(_, _, process, _)| *process)
                        .unwrap_or_default(),
                    RULE_PATTERNS
                        .iter()
                        .find(|(id, ..)| *id == rule.id)
                        .and_then(|(_, _, _, title)| *title),
                )
            })
            .collect();
        assert_eq!(written[0].0, "zoom");
        assert_eq!(written[0].2, r"^zoom\.exe$");
        assert_eq!(written[1].1, "Microsoft Teams");
        assert_eq!(written[7].3, None);
        // The same rule compiled twice is the same rule.
        assert_eq!(rules(), all);
    }

    #[test]
    fn a_csv_line_keeps_commas_and_quotes_inside_quotes() {
        assert_eq!(parse_csv_line(""), vec![""]);
        assert_eq!(parse_csv_line("a,b,c"), vec!["a", "b", "c"]);
        assert_eq!(parse_csv_line("a,,c"), vec!["a", "", "c"]);
        assert_eq!(parse_csv_line("a,b,"), vec!["a", "b", ""]);
        assert_eq!(
            parse_csv_line(r#""a,b","c""#),
            vec!["a,b".to_string(), "c".to_string()]
        );
        // A doubled quote is one quote.
        assert_eq!(
            parse_csv_line(r#""say ""hi""",x"#),
            vec!["say \"hi\"".to_string(), "x".to_string()]
        );
        // A quote in the middle of a field opens a quoted part.
        assert_eq!(parse_csv_line(r#"a"b,c"d"#), vec!["ab,cd".to_string()]);
        // An unterminated quote takes the rest of the line.
        assert_eq!(
            parse_csv_line(r#"a,"b,c"#),
            vec!["a".to_string(), "b,c".to_string()]
        );
        // Characters outside ASCII are fields like any other.
        assert_eq!(
            parse_csv_line("é,日本"),
            vec!["é".to_string(), "日本".to_string()]
        );
    }

    #[test]
    fn a_listing_becomes_rows_of_image_and_title() {
        let csv = concat!(
            r#""zoom.exe","1234","Console","1","2,000 K","Running","DESKTOP","1","Zoom Meeting""#,
            "\r\n",
            r#""svchost.exe","60","","","","","","","N/A""#,
            "\n",
            "\r\n",
            "   \n",
            r#""","1","","","","","","",""""#,
            "\n",
            r#" "chrome.exe" , "9" , "" , "" , "" , "" , "" , "1" , " A page " "#,
            "\n",
            r#""a,b.exe","1","","","","","","","x,y""#,
            "\r",
        );
        let rows = parse_tasklist_csv(csv);
        assert_eq!(
            rows,
            vec![
                row("zoom.exe", "Zoom Meeting"),
                row("svchost.exe", "N/A"),
                row("chrome.exe", "A page"),
                row("a,b.exe", "x,y"),
            ]
        );
        assert!(parse_tasklist_csv("").is_empty());
        assert!(parse_tasklist_csv("\n\r\n").is_empty());
    }

    #[test]
    fn an_app_that_runs_all_day_needs_a_title_that_says_a_call() {
        let rules = rules();
        let by_id = |id: &str| rules.iter().find(|rule| rule.id == id).expect("a rule");
        // Zoom: the process, and a window that says so.
        assert!(by_id("zoom").matches("zoom.exe", "Zoom Meeting"));
        assert!(by_id("zoom").matches("ZOOM.EXE", "zoom meeting"));
        assert!(!by_id("zoom").matches("zoom.exe", "Zoom"));
        assert!(!by_id("zoom").matches("zoom.exe", "N/A"));
        assert!(!by_id("zoom").matches("zoomcrash.exe", "Zoom Meeting"));
        assert!(!by_id("zoom").matches("myzoom.exe", "Zoom Meeting"));
        // Teams: either word order, as whole words.
        assert!(by_id("teams").matches("ms-teams.exe", "Teams meeting"));
        assert!(by_id("teams").matches("teams.exe", "Call with Teams"));
        assert!(by_id("teams").matches("Teams.exe", "Microsoft Teams | Meeting"));
        assert!(!by_id("teams").matches("teams.exe", "Microsoft Teams"));
        assert!(!by_id("teams").matches("teams.exe", "N/A"));
        assert!(!by_id("teams").matches("teams.exe", "Meetings in Teams"));
        assert!(!by_id("teams").matches("teams.exe", "Calling all teams"));
        assert!(!by_id("teams").matches("ms-teams.exe", "teams"));
        // Slack: a huddle.
        assert!(by_id("slack").matches("slack.exe", "Huddle"));
        assert!(!by_id("slack").matches("slack.exe", "Slack | general"));
        // The rest: the process is enough.
        for (id, process) in [
            ("webex", "webex.exe"),
            ("webex", "ciscowebexstart.exe"),
            ("webex", "atmgr.exe"),
            ("discord", "Discord.exe"),
            ("whatsapp", "whatsapp.exe"),
            ("lark", "lark.exe"),
            ("lark", "feishu.exe"),
            ("chime", "chime.exe"),
        ] {
            assert!(by_id(id).matches(process, "N/A"), "{id} {process}");
            assert!(by_id(id).matches(process, "anything at all"), "{id}");
        }
        assert!(!by_id("webex").matches("webex.exe.bak", "N/A"));
        assert!(!by_id("discord").matches("discordbot.exe", "N/A"));
        assert!(!by_id("chime").matches("chime.exe ", "N/A"));
        // Browsers are not watched.
        for image in ["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe"] {
            assert!(rules.iter().all(|rule| !rule.matches(image, "Google Meet")));
        }
    }

    #[test]
    fn each_app_is_reported_once_in_the_order_it_was_seen() {
        let rows = vec![
            row("explorer.exe", "Desktop"),
            row("teams.exe", "Meeting | Microsoft Teams"),
            row("zoom.exe", "Zoom Meeting"),
            row("zoom.exe", "Zoom Meeting"),
            row("teams.exe", "Another call with Teams"),
            row("discord.exe", "N/A"),
        ];
        let apps = detect_meetings(&rows);
        assert_eq!(ids(&apps), vec!["teams", "zoom", "discord"]);
        assert_eq!(
            apps[0],
            MeetingApp {
                id: "teams".to_string(),
                name: "Microsoft Teams".to_string(),
                process: "teams.exe".to_string(),
                title: "Meeting | Microsoft Teams".to_string(),
            }
        );
        assert_eq!(apps[1].title, "Zoom Meeting");
        assert_eq!(apps[2].process, "discord.exe");
        // A listing with nothing in a call is no apps.
        assert!(detect_meetings(&[row("zoom.exe", "Zoom"), row("code.exe", "N/A")]).is_empty());
        assert!(detect_meetings(&[]).is_empty());
        // The order of the apps is the order of the rows, not of the rules.
        let rows = vec![row("chime.exe", "N/A"), row("zoom.exe", "Zoom Meeting")];
        assert_eq!(ids(&detect_meetings(&rows)), vec!["chime", "zoom"]);
    }

    /// A runner that answers with what a queue holds, one answer per call,
    /// and takes `first_delay` to answer the first time.
    struct Scripted {
        answers: Arc<Mutex<Vec<Result<String, String>>>>,
        calls: Arc<AtomicUsize>,
        first_delay: Duration,
    }

    impl Runner for Scripted {
        fn run(&mut self) -> Result<String, String> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                thread::sleep(self.first_delay);
            }
            let mut answers = self.answers.lock().expect("the answers");
            if answers.is_empty() {
                Ok(String::new())
            } else {
                answers.remove(0)
            }
        }
    }

    fn scripted(answers: Vec<Result<String, String>>) -> (Scripted, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        (
            Scripted {
                answers: Arc::new(Mutex::new(answers)),
                calls: calls.clone(),
                first_delay: Duration::ZERO,
            },
            calls,
        )
    }

    fn meeting_listing() -> String {
        String::from(
            r#""zoom.exe","1","","","","","","1","Zoom Meeting"
"code.exe","2","","","","","","1","N/A"
"#,
        )
    }

    #[test]
    fn a_change_is_reported_once() {
        let (runner, calls) = scripted(vec![
            Ok(String::new()),
            Ok(meeting_listing()),
            Ok(meeting_listing()),
            Ok(String::from(
                r#""discord.exe","1","","","","","","1","N/A""#,
            )),
            Ok(String::from(
                r#""discord.exe","1","","","","","","1","N/A""#,
            )),
        ]);
        let mut detector = Detector::with_timing(runner, Duration::ZERO, Duration::from_secs(5));
        let mut seen: Vec<Vec<String>> = Vec::new();
        let mut record = |apps: &[MeetingApp]| {
            seen.push(ids(apps).iter().map(|id| id.to_string()).collect());
        };

        // Nothing in a call is what the detector starts with.
        assert_eq!(detector.poll(&mut record), Outcome::Unchanged);
        assert_eq!(detector.poll(&mut record), Outcome::Changed);
        assert_eq!(detector.poll(&mut record), Outcome::Unchanged);
        assert_eq!(detector.poll(&mut record), Outcome::Changed);
        assert_eq!(detector.poll(&mut record), Outcome::Unchanged);
        assert_eq!(calls.load(Ordering::SeqCst), 5);

        // The same apps in another order are not a change.
        let same = r#""code.exe","2","","","","","","1","N/A"
"zoom.exe","1","","","","","","1","Zoom Meeting"
"#;
        let mut detector = Detector::with_timing(
            scripted(vec![Ok(String::new()), Ok(same.to_string())]).0,
            Duration::ZERO,
            Duration::from_secs(5),
        );
        assert_eq!(detector.poll(&mut record), Outcome::Unchanged);
        assert_eq!(detector.poll(&mut record), Outcome::Changed);

        assert_eq!(
            seen,
            vec![
                vec!["zoom".to_string()],
                vec!["discord".to_string()],
                vec!["zoom".to_string()],
            ]
        );
    }

    #[test]
    fn a_listing_that_fails_skips_the_round() {
        let (runner, calls) = scripted(vec![
            Err(String::from("tasklist was not found")),
            Ok(meeting_listing()),
        ]);
        let mut detector = Detector::with_timing(runner, Duration::ZERO, Duration::from_secs(5));
        let seen = Arc::new(AtomicUsize::new(0));
        let changes = seen.clone();
        let mut record = |_: &[MeetingApp]| {
            changes.fetch_add(1, Ordering::SeqCst);
        };
        assert_eq!(
            detector.poll(&mut record),
            Outcome::Failed(String::from("tasklist was not found"))
        );
        assert_eq!(seen.load(Ordering::SeqCst), 0);
        // The next round is a round like any other.
        assert_eq!(detector.poll(&mut record), Outcome::Changed);
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_listing_that_takes_too_long_does_not_hold_up_the_next_rounds() {
        let (mut runner, calls) = scripted(vec![Ok(meeting_listing()), Ok(String::new())]);
        runner.first_delay = Duration::from_millis(300);
        let mut detector = Detector::with_timing(runner, Duration::ZERO, Duration::from_millis(30));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let changes = seen.clone();
        let mut record = |apps: &[MeetingApp]| {
            changes.lock().expect("the changes").push(
                ids(apps)
                    .iter()
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>(),
            );
        };

        let started = Instant::now();
        assert_eq!(detector.poll(&mut record), Outcome::TimedOut);
        assert!(
            started.elapsed() < Duration::from_millis(250),
            "the round waited"
        );
        // The listing is still running: no second listing is started.
        assert_eq!(detector.poll(&mut record), Outcome::Busy);
        assert_eq!(detector.poll(&mut record), Outcome::Busy);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(seen.lock().expect("the changes").is_empty());
        // When it has come, the next round takes its result.
        thread::sleep(Duration::from_millis(400));
        assert_eq!(detector.poll(&mut record), Outcome::Changed);
        assert_eq!(
            *seen.lock().expect("the changes"),
            vec![vec!["zoom".to_string()]]
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // And then a round of its own, which answers at once.
        assert_eq!(detector.poll(&mut record), Outcome::Changed);
        assert_eq!(
            *seen.lock().expect("the changes"),
            vec![vec!["zoom".to_string()], Vec::<String>::new()]
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_closure_is_a_runner() {
        let mut detector = Detector::with_timing(
            || Ok(meeting_listing()),
            Duration::ZERO,
            Duration::from_secs(5),
        );
        let mut seen = 0;
        assert_eq!(detector.poll(&mut |_| seen += 1), Outcome::Changed);
        assert_eq!(seen, 1);
    }

    #[test]
    fn watching_polls_until_it_is_told_to_stop() {
        let (runner, calls) = scripted(vec![
            Ok(String::new()),
            Ok(meeting_listing()),
            Ok(meeting_listing()),
            Ok(meeting_listing()),
        ]);
        let mut detector =
            Detector::with_timing(runner, Duration::from_millis(20), Duration::from_secs(5));
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let changes = seen.clone();
        let asked = stop.clone();
        let watch = thread::spawn(move || {
            let mut record = |apps: &[MeetingApp]| {
                changes.lock().expect("the changes").push(ids(apps).len());
            };
            detector.watch(&asked, &mut record);
            detector
        });
        // Nothing in a call, then a meeting, then the same meeting again,
        // then nothing: two changes, whatever the machine's timing.
        let deadline = Instant::now() + Duration::from_secs(10);
        while seen.lock().expect("the changes").len() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        stop.store(true, Ordering::Relaxed);
        let detector = watch.join().expect("the watcher");
        assert_eq!(*seen.lock().expect("the changes"), vec![1, 0]);
        assert!(
            calls.load(Ordering::SeqCst) >= 5,
            "{}",
            calls.load(Ordering::SeqCst)
        );
        // The watcher is stopped: no more listings.
        let before = calls.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(100));
        drop(detector);
        assert_eq!(calls.load(Ordering::SeqCst), before);
    }
}
