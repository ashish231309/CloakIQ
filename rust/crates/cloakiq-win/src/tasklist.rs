//! The process listing the meeting detector reads.
//!
//! Ported from `tasklistRunner` in `electron/meetingDetect.ts`: `tasklist
//! /FO CSV /V /NH`, with no window of its own, at most 8 MiB of output and
//! four seconds to finish. It is a listing of processes, not a capture: it
//! never touches the screen.
//!
//! How a listing is run — what it writes, how much of it, how long it may
//! take, what a failure says — is the same for any program and is tested
//! on any machine. The command itself is Windows'.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use cloakiq_core::meetings::Runner;

/// The program that lists the processes.
pub const PROGRAM: &str = "tasklist";
/// Its arguments: CSV, verbose (which adds the window title), no header.
pub const ARGUMENTS: [&str; 4] = ["/FO", "CSV", "/V", "/NH"];
/// The most the listing may be.
pub const MAX_OUTPUT: usize = 8 * 1024 * 1024;
/// How long the listing may take.
pub const TIMEOUT: Duration = Duration::from_millis(4_000);

/// `CREATE_NO_WINDOW`: the listing must not open a console window over
/// what the user is sharing.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Runs `tasklist /FO CSV /V /NH` and returns what it wrote.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tasklist;

impl Runner for Tasklist {
    fn run(&mut self) -> Result<String, String> {
        let mut command = Command::new(PROGRAM);
        command.args(ARGUMENTS);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        listing(&mut command, MAX_OUTPUT, TIMEOUT)
    }
}

/// What a listing says, as text. `tasklist` writes in the code page of the
/// console, which is not UTF-8; what cannot be read as UTF-8 is replaced,
/// as the Electron app's decoding does. The process names and the words the
/// rules look for are ASCII, so they are the same either way.
pub fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Runs a program that lists processes and returns what it wrote.
///
/// It writes at most `limit` bytes and has `timeout` to finish; one that
/// takes longer is stopped. A program that fails, or writes more than the
/// limit, is an error and not a listing.
fn listing(command: &mut Command, limit: usize, timeout: Duration) -> Result<String, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{program} could not be started: {error}"))?;

    // What the program writes is read on a thread of its own, so that a
    // full pipe cannot stop the program and the wait can have a limit.
    let mut stdout = child.stdout.take().expect("the output is piped");
    let (written, output) = channel();
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        // One byte more than the limit, which is how passing it is known.
        let read = (&mut stdout).take(limit as u64 + 1).read_to_end(&mut bytes);
        let _ = written.send(read.map(|_| bytes));
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                // As the Electron app's timeout does: stop the program.
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{program} did not finish in {} ms",
                    timeout.as_millis()
                ));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} could not be waited for: {error}"));
            }
        }
    };

    let bytes = match output.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => return Err(format!("what {program} wrote could not be read: {error}")),
        Err(RecvTimeoutError::Timeout) => return Err(format!("what {program} wrote did not end")),
        Err(RecvTimeoutError::Disconnected) => {
            return Err(format!("what {program} wrote could not be read"))
        }
    };
    let _ = reader.join();

    if bytes.len() > limit {
        return Err(format!("{program} wrote more than {limit} bytes"));
    }
    if !status.success() {
        let mut errors = Vec::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = (&mut stderr).take(4096).read_to_end(&mut errors);
        }
        let code = status
            .code()
            .map_or_else(|| String::from("a signal"), |code| code.to_string());
        let message = decode(&errors);
        let message = message.trim();
        return Err(if message.is_empty() {
            format!("{program} exited with {code}")
        } else {
            format!("{program} exited with {code}: {message}")
        });
    }
    Ok(decode(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that writes `script` with `sh`.
    #[cfg(unix)]
    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        command
    }

    #[cfg(unix)]
    #[test]
    fn what_the_program_writes_is_the_listing() {
        let mut command =
            shell(r#"printf '"zoom.exe","1","Zoom Meeting"\r\n"code.exe","2","N/A"\r\n'"#);
        let text = listing(&mut command, MAX_OUTPUT, TIMEOUT).expect("a listing");
        assert_eq!(
            text,
            "\"zoom.exe\",\"1\",\"Zoom Meeting\"\r\n\"code.exe\",\"2\",\"N/A\"\r\n"
        );
        // Nothing at all is a listing too: no meeting.
        let mut command = shell("exit 0");
        assert_eq!(
            listing(&mut command, MAX_OUTPUT, TIMEOUT),
            Ok(String::new())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let mut command = Command::new("cloakiq-no-such-program");
        let error = listing(&mut command, MAX_OUTPUT, TIMEOUT).expect_err("no program");
        assert!(
            error.starts_with("cloakiq-no-such-program could not be started:"),
            "{error}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_fails_says_why() {
        let mut command = shell("echo 'tasklist is not recognised' >&2; exit 1");
        let error = listing(&mut command, MAX_OUTPUT, TIMEOUT).expect_err("a failure");
        assert_eq!(error, "sh exited with 1: tasklist is not recognised");
        // Nothing on the error stream: the code is all there is to say.
        let mut command = shell("exit 5");
        assert_eq!(
            listing(&mut command, MAX_OUTPUT, TIMEOUT).expect_err("a failure"),
            "sh exited with 5"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_writes_more_than_the_limit_is_an_error() {
        let mut command = shell("head -c 1000 /dev/zero | tr '\\0' a");
        let error = listing(&mut command, 100, TIMEOUT).expect_err("too much");
        assert_eq!(error, "sh wrote more than 100 bytes");
        // The same program under the limit is a listing.
        let mut command = shell("head -c 1000 /dev/zero | tr '\\0' a");
        let text = listing(&mut command, 1000, TIMEOUT).expect("a listing");
        assert_eq!(text.len(), 1000);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_never_finishes_is_stopped() {
        // `exec` makes the program that is waited for the one that sleeps,
        // so that stopping it leaves nothing behind.
        let mut command = shell("exec sleep 30");
        let started = Instant::now();
        let error =
            listing(&mut command, MAX_OUTPUT, Duration::from_millis(300)).expect_err("too slow");
        assert_eq!(error, "sh did not finish in 300 ms");
        assert!(started.elapsed() < Duration::from_secs(10), "it waited");
        // A program that finishes in time is not stopped.
        let mut command = shell("sleep 0.05; echo done");
        assert_eq!(
            listing(&mut command, MAX_OUTPUT, Duration::from_secs(10)),
            Ok(String::from("done\n"))
        );
    }

    #[test]
    fn what_cannot_be_read_as_text_is_replaced() {
        assert_eq!(decode(b"zoom.exe"), "zoom.exe");
        assert_eq!(decode(&[0xff, 0xfe, b'a']), "\u{fffd}\u{fffd}a");
        assert_eq!(decode("Teams – Meeting".as_bytes()), "Teams – Meeting");
        assert_eq!(decode(&[]), "");
    }

    /// On Windows, with the real program: the listing is rows the meeting
    /// detector can read.
    #[cfg(windows)]
    #[test]
    fn the_real_listing_is_rows_of_a_process_and_a_title() {
        use cloakiq_core::meetings::parse_tasklist_csv;

        let text = Tasklist.run().expect("tasklist");
        let rows = parse_tasklist_csv(&text);
        assert!(rows.len() >= 20, "{} rows", rows.len());
        assert!(
            rows.iter()
                .any(|row| row.image.eq_ignore_ascii_case("svchost.exe")),
            "no svchost.exe in {} rows",
            rows.len()
        );
        for row in &rows {
            assert!(!row.image.is_empty());
            assert!(!row.title.is_empty());
        }
        // It takes far less than the time a listing is given.
        let started = Instant::now();
        Tasklist.run().expect("tasklist again");
        assert!(started.elapsed() < TIMEOUT);
    }
}
