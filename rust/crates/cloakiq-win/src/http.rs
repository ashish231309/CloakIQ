//! HTTP for the AI providers, on Windows' own HTTP stack.
//!
//! `cloakiq-core::provider` builds every request and reads every answer;
//! this module only sends and receives. It calls `winhttp.dll`, so the proxy
//! settings, the TLS versions and the certificate store are the ones Windows
//! itself uses, and the workspace keeps its promise of no third-party
//! dependency.
//!
//! Two things a request needs that a plain blocking client does not give:
//!
//! * **Stopping.** Every request carries a [`Cancel`] flag, and the caller
//!   looks at it and at the clock while it waits. That is how a hedge stops
//!   the request that lost and how the user stops an answer in the middle.
//! * **A limit.** The whole request — connecting, waiting for the first
//!   token and reading the answer — must be over within [`Timeouts::total`]
//!   (60 s, as in the Electron app), and each step has its own limit.
//!
//! WinHTTP is called from a thread of this module's own, one per request,
//! which is the only thread that ever touches that request's handles. The
//! thread that asked for the answer never blocks in Windows: it waits for
//! the worker to hand over the next piece, and gives up on the worker the
//! moment the request is stopped or its time is up. A worker that was given
//! up on finishes the Windows call it is in (the per-step limits end it),
//! finds nobody listening and closes its handles.
//!
//! One WinHTTP behaviour shapes the worker: a read that asks for more than
//! Windows has waits until the buffer is full or the answer is over. An
//! answer that is still being written would then never be handed over, so
//! each read asks for exactly what Windows says is there.
//!
//! The calls are compiled on Windows only.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cloakiq_core::provider::{Cancel, Http, HttpRequest, Response, TransportError};

type Handle = *mut c_void;

/// Use the proxy settings Windows is configured with.
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
/// The connection is TLS.
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_STATUS_TEXT: u32 = 20;
const WINHTTP_QUERY_RAW_HEADERS_CRLF: u32 = 22;
/// The value is a number, not text.
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_WINHTTP_TIMEOUT: u32 = 12_002;
const ERROR_WINHTTP_NAME_NOT_RESOLVED: u32 = 12_007;
const ERROR_WINHTTP_OPERATION_CANCELLED: u32 = 12_017;
const ERROR_WINHTTP_CANNOT_CONNECT: u32 = 12_029;
const ERROR_WINHTTP_CONNECTION_ERROR: u32 = 12_030;
const ERROR_WINHTTP_INVALID_SERVER_RESPONSE: u32 = 12_152;
const ERROR_WINHTTP_SECURE_FAILURE: u32 = 12_175;

/// How often the waiting side looks at the stop flag and at the clock.
const POLL_EVERY: Duration = Duration::from_millis(20);

/// How much of an answer is read from Windows at a time.
const READ_BUFFER: usize = 16 * 1024;

const ABORTED: &str = "The operation was aborted";
const TIMED_OUT: &str = "The operation timed out";

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        proxy_bypass: *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        connect: Handle,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
        context: usize,
    ) -> Handle;
    fn WinHttpSendRequest(
        request: Handle,
        headers: *const u16,
        headers_length: u32,
        optional: *const c_void,
        optional_length: u32,
        total_length: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: Handle, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        request: Handle,
        level: u32,
        name: *const u16,
        buffer: *mut c_void,
        buffer_length: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpQueryDataAvailable(request: Handle, available: *mut u32) -> i32;
    fn WinHttpReadData(request: Handle, buffer: *mut c_void, to_read: u32, read: *mut u32) -> i32;
    fn WinHttpSetTimeouts(
        handle: Handle,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

/// How long each step of a request may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// Finding the address of the host.
    pub resolve: Duration,
    /// Opening the connection.
    pub connect: Duration,
    /// Sending the request.
    pub send: Duration,
    /// Waiting for the next piece of the answer.
    pub receive: Duration,
    /// The whole request, from the first byte sent to the last one read.
    pub total: Duration,
}

impl Default for Timeouts {
    fn default() -> Timeouts {
        Timeouts {
            resolve: Duration::from_secs(10),
            connect: Duration::from_secs(10),
            send: Duration::from_secs(30),
            // The Electron app has no limit of its own between two pieces;
            // the whole answer has 60 s, and so has each wait here.
            receive: Duration::from_secs(60),
            total: Duration::from_secs(60),
        }
    }
}

/// The WinHTTP session. It is shared by every request and closed when the
/// last request that may still be using it is gone.
struct Session(usize);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session handle, closed once.
        unsafe {
            WinHttpCloseHandle(self.0 as Handle);
        }
    }
}

/// The HTTP client. One is made for the app and shared by every request.
pub struct WinHttp {
    session: Arc<Mutex<Session>>,
    timeouts: Timeouts,
}

impl WinHttp {
    /// Opens a session with the default limits.
    pub fn new() -> Result<WinHttp, TransportError> {
        WinHttp::with_timeouts(Timeouts::default())
    }

    /// Opens a session with these limits.
    pub fn with_timeouts(timeouts: Timeouts) -> Result<WinHttp, TransportError> {
        let agent = wide(&format!("CloakIQ/{}", env!("CARGO_PKG_VERSION")));
        // SAFETY: the string is null-terminated and outlives the call.
        let session = unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            )
        };
        if session.is_null() {
            return Err(TransportError::Failed(describe(last_error())));
        }
        // SAFETY: a session handle that was just opened.
        unsafe {
            WinHttpSetTimeouts(
                session,
                ms(timeouts.resolve),
                ms(timeouts.connect),
                ms(timeouts.send),
                ms(timeouts.receive),
            );
        }
        Ok(WinHttp {
            session: Arc::new(Mutex::new(Session(session as usize))),
            timeouts,
        })
    }
}

impl Http for WinHttp {
    fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError> {
        if request.cancel.is_cancelled() {
            return Err(TransportError::Aborted(ABORTED.to_string()));
        }
        let url = parse_url(&request.url).ok_or_else(|| {
            TransportError::Failed("the address is not an HTTP or HTTPS URL".to_string())
        })?;
        let headers = header_block(&request.headers)?;
        let body_length = u32::try_from(request.body.len())
            .map_err(|_| TransportError::Failed("the request is too large to send".to_string()))?;
        let plan = Plan {
            secure: url.secure,
            host: wide(&url.host),
            port: url.port,
            target: wide(&url.target),
            method: wide(request.method),
            header_count: (headers.len() - 1) as u32,
            headers,
            body: request.body.clone(),
            body_length,
        };
        let (commands, commands_rx) = mpsc::channel::<()>();
        let (replies, replies_rx) = mpsc::channel::<Reply>();
        let session = Arc::clone(&self.session);
        thread::Builder::new()
            .name("cloakiq-http".to_string())
            .spawn(move || work(&session, &plan, &commands_rx, &replies))
            .map_err(|error| {
                TransportError::Failed(format!("the request could not be started: {error}"))
            })?;

        let cancel = request.cancel.clone();
        let deadline = Instant::now() + self.timeouts.total;
        match wait(&replies_rx, &cancel, deadline)? {
            Reply::Sent {
                status,
                status_text,
                headers,
            } => Ok(Box::new(WinHttpResponse {
                commands,
                replies: replies_rx,
                status,
                status_text,
                headers,
                cancel,
                deadline,
            })),
            Reply::Failed(code) => Err(failure(code, &cancel)),
            Reply::Data(_) | Reply::End => Err(TransportError::Failed(
                "the request ended without an answer".to_string(),
            )),
        }
    }
}

/// Everything the worker needs to send one request. The strings are in the
/// form Windows takes, each with its null at the end.
struct Plan {
    secure: bool,
    host: Vec<u16>,
    port: u16,
    target: Vec<u16>,
    method: Vec<u16>,
    headers: Vec<u16>,
    /// The length of the header block in characters, without the null.
    header_count: u32,
    body: Vec<u8>,
    body_length: u32,
}

/// What the worker hands to the thread that is waiting.
enum Reply {
    /// The request is out and the status, reason and headers have
    /// arrived.
    Sent {
        status: u16,
        status_text: String,
        headers: Vec<(String, String)>,
    },
    /// The next piece of the answer.
    Data(Vec<u8>),
    /// The answer is complete.
    End,
    /// A Windows call failed with this code.
    Failed(u32),
}

/// Sends one request and reads its answer, on the thread that owns the
/// request's handles. It stops when the waiting side asks for nothing more,
/// which is also what happens when that side gives up.
fn work(session: &Mutex<Session>, plan: &Plan, commands: &Receiver<()>, replies: &Sender<Reply>) {
    // One thread at a time uses the session handle.
    let connect = {
        let session = session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // SAFETY: the session is open and the string is null-terminated.
        unsafe { WinHttpConnect(session.0 as Handle, plan.host.as_ptr(), plan.port, 0) }
    };
    if connect.is_null() {
        let _ = replies.send(Reply::Failed(last_error()));
        return;
    }
    // SAFETY: the connection is open and the strings are null-terminated.
    let opened = unsafe {
        WinHttpOpenRequest(
            connect,
            plan.method.as_ptr(),
            plan.target.as_ptr(),
            null(),
            null(),
            null(),
            if plan.secure { WINHTTP_FLAG_SECURE } else { 0 },
            0,
        )
    };
    if opened.is_null() {
        let code = last_error();
        // SAFETY: the connection handle, closed once.
        unsafe {
            WinHttpCloseHandle(connect);
        }
        let _ = replies.send(Reply::Failed(code));
        return;
    }

    // SAFETY: every pointer is valid for the length given, and the buffers
    // live until the call returns.
    let sent = unsafe {
        WinHttpSendRequest(
            opened,
            plan.headers.as_ptr(),
            plan.header_count,
            plan.body.as_ptr() as *const c_void,
            plan.body_length,
            plan.body_length,
            0,
        )
    };
    // SAFETY: the request handle is open.
    let received = if sent != 0 {
        unsafe { WinHttpReceiveResponse(opened, null_mut()) }
    } else {
        0
    };
    if received == 0 {
        let code = last_error();
        // SAFETY: the two handles of this request, closed once.
        unsafe {
            WinHttpCloseHandle(opened);
            WinHttpCloseHandle(connect);
        }
        let _ = replies.send(Reply::Failed(code));
        return;
    }
    let status = query_status(opened).unwrap_or(0);
    let status_text = query_text(opened).unwrap_or_default();
    let headers = query_headers(opened);
    if replies
        .send(Reply::Sent {
            status,
            status_text,
            headers,
        })
        .is_err()
    {
        // SAFETY: the two handles of this request, closed once.
        unsafe {
            WinHttpCloseHandle(opened);
            WinHttpCloseHandle(connect);
        }
        return;
    }

    let mut buffer = vec![0; READ_BUFFER];
    loop {
        // The waiting side asks for one piece at a time, and is gone when
        // it has what it needs or has given up.
        if commands.recv().is_err() {
            break;
        }
        let mut available: u32 = 0;
        // SAFETY: the handle is open and the pointer is valid.
        if unsafe { WinHttpQueryDataAvailable(opened, &mut available) } == 0 {
            let _ = replies.send(Reply::Failed(last_error()));
            break;
        }
        // Ask for what Windows says is there. Asking for more makes
        // Windows wait until the buffer is full or the answer is over, and
        // an answer that is still being written would never arrive. When
        // Windows says there is nothing, one byte is asked for: a read of
        // zero bytes is the end of the answer, and a read that fails says
        // the answer was cut short.
        let wanted = if available == 0 {
            1
        } else {
            available.min(buffer.len() as u32)
        };
        let mut read: u32 = 0;
        // SAFETY: the buffer holds `READ_BUFFER` bytes, and `wanted` is at
        // least 1 and at most that.
        if unsafe {
            WinHttpReadData(
                opened,
                buffer.as_mut_ptr() as *mut c_void,
                wanted,
                &mut read,
            )
        } == 0
        {
            let _ = replies.send(Reply::Failed(last_error()));
            break;
        }
        if read == 0 {
            let _ = replies.send(Reply::End);
            break;
        }
        if replies
            .send(Reply::Data(buffer[..read as usize].to_vec()))
            .is_err()
        {
            break;
        }
    }
    // SAFETY: the two handles of this request, closed once.
    unsafe {
        WinHttpCloseHandle(opened);
        WinHttpCloseHandle(connect);
    }
}

/// Waits for the worker to hand over something, looking at the stop flag and
/// the clock in between.
fn wait(
    replies: &Receiver<Reply>,
    cancel: &Cancel,
    deadline: Instant,
) -> Result<Reply, TransportError> {
    loop {
        if cancel.is_cancelled() {
            return Err(TransportError::Aborted(ABORTED.to_string()));
        }
        if Instant::now() >= deadline {
            return Err(TransportError::Aborted(TIMED_OUT.to_string()));
        }
        match replies.recv_timeout(POLL_EVERY) {
            Ok(reply) => return Ok(reply),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(TransportError::Failed(
                    "the request ended without an answer".to_string(),
                ));
            }
        }
    }
}

/// An answer that is being read.
struct WinHttpResponse {
    commands: Sender<()>,
    replies: Receiver<Reply>,
    status: u16,
    status_text: String,
    headers: Vec<(String, String)>,
    cancel: Cancel,
    deadline: Instant,
}

impl Response for WinHttpResponse {
    fn status(&self) -> u16 {
        self.status
    }

    fn status_text(&self) -> &str {
        &self.status_text
    }

    fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.clone())
    }

    fn read(&mut self, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), TransportError> {
        loop {
            if self.commands.send(()).is_err() {
                return Err(TransportError::Failed(
                    "the request ended without an answer".to_string(),
                ));
            }
            match wait(&self.replies, &self.cancel, self.deadline)? {
                Reply::Data(bytes) => {
                    if !on_chunk(&bytes) {
                        return Ok(());
                    }
                }
                Reply::End => return Ok(()),
                Reply::Failed(code) => return Err(failure(code, &self.cancel)),
                // The status only comes once, before the first piece.
                Reply::Sent { .. } => continue,
            }
        }
    }
}

/// What a failed Windows call means for the request.
fn failure(code: u32, cancel: &Cancel) -> TransportError {
    if cancel.is_cancelled() || code == ERROR_WINHTTP_OPERATION_CANCELLED {
        return TransportError::Aborted(ABORTED.to_string());
    }
    if code == ERROR_WINHTTP_TIMEOUT {
        return TransportError::Aborted(TIMED_OUT.to_string());
    }
    TransportError::Failed(describe(code))
}

/// A Windows error in words a user can read. It never holds an address, a
/// key or a body.
fn describe(code: u32) -> String {
    let text = match code {
        ERROR_WINHTTP_NAME_NOT_RESOLVED => "the host name could not be resolved",
        ERROR_WINHTTP_CANNOT_CONNECT => "the connection to the server failed",
        ERROR_WINHTTP_CONNECTION_ERROR => "the connection to the server was lost",
        ERROR_WINHTTP_INVALID_SERVER_RESPONSE => "the answer was cut short or could not be read",
        ERROR_WINHTTP_SECURE_FAILURE => "the secure connection could not be made",
        ERROR_WINHTTP_TIMEOUT => "the request timed out",
        ERROR_INVALID_HANDLE => "the request was closed",
        _ => return format!("Windows error {code}"),
    };
    text.to_string()
}

pub(crate) fn last_error() -> u32 {
    // SAFETY: no arguments, no state.
    unsafe { GetLastError() }
}

pub(crate) fn ms(duration: Duration) -> i32 {
    duration.as_millis().min(i32::MAX as u128) as i32
}

/// A string as Windows wants it: UTF-16 with a null at the end.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The parts of an address WinHTTP is given.
pub(crate) struct Url {
    pub(crate) secure: bool,
    pub(crate) host: String,
    pub(crate) port: u16,
    /// The path and the query, always starting with `/`.
    pub(crate) target: String,
}

pub(crate) fn parse_url(url: &str) -> Option<Url> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest[..end].rsplit('@').next().unwrap_or("");
    let path = &rest[end..];
    let (host, port) = match authority.rfind(']') {
        // An IPv6 address in brackets.
        Some(close) => {
            let after = &authority[close + 1..];
            let port = if after.is_empty() {
                None
            } else {
                Some(after.strip_prefix(':')?.parse::<u16>().ok()?)
            };
            (&authority[..=close], port)
        }
        None => match authority.rsplit_once(':') {
            Some((host, digits)) => {
                let port = if digits.is_empty() {
                    None
                } else {
                    Some(digits.parse::<u16>().ok()?)
                };
                (host, port)
            }
            None => (authority, None),
        },
    };
    if host.is_empty() {
        return None;
    }
    let path = path.split('#').next().unwrap_or("");
    Some(Url {
        secure,
        host: host.to_string(),
        port: port.unwrap_or(if secure { 443 } else { 80 }),
        target: if path.is_empty() || path.starts_with('?') {
            format!("/{path}")
        } else {
            path.to_string()
        },
    })
}

/// The headers as the one block of text WinHTTP takes. A header that holds
/// a line break could add headers of its own, so it is refused.
fn header_block(headers: &[(String, String)]) -> Result<Vec<u16>, TransportError> {
    let mut block = String::new();
    for (name, value) in headers {
        let broken = |text: &str| text.contains(['\r', '\n', '\0']);
        if name.is_empty() || name.contains(':') || broken(name) || broken(value) {
            return Err(TransportError::Failed(
                "a header holds a character that cannot be sent".to_string(),
            ));
        }
        block.push_str(name);
        block.push_str(": ");
        block.push_str(value);
        block.push_str("\r\n");
    }
    Ok(wide(&block))
}

pub(crate) fn query_status(handle: Handle) -> Option<u16> {
    let mut code: u32 = 0;
    let mut size: u32 = 4;
    // SAFETY: a number is written through the pointer, and the size says
    // how many bytes there are.
    let ok = unsafe {
        WinHttpQueryHeaders(
            handle,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut code as *mut u32 as *mut c_void,
            &mut size,
            null_mut(),
        )
    };
    (ok != 0).then_some(code as u16)
}

fn query_text(handle: Handle) -> Option<String> {
    let mut size: u32 = 0;
    // SAFETY: a null buffer asks for the size.
    let ok = unsafe {
        WinHttpQueryHeaders(
            handle,
            WINHTTP_QUERY_STATUS_TEXT,
            null(),
            null_mut(),
            &mut size,
            null_mut(),
        )
    };
    if ok == 0 && last_error() != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let mut buffer = vec![0u16; size as usize / 2 + 1];
    // SAFETY: the buffer holds at least `size` bytes.
    let ok = unsafe {
        WinHttpQueryHeaders(
            handle,
            WINHTTP_QUERY_STATUS_TEXT,
            null(),
            buffer.as_mut_ptr() as *mut c_void,
            &mut size,
            null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let len = (size as usize / 2).min(buffer.len());
    let text: String = char::decode_utf16(buffer[..len].iter().copied())
        .map(|unit| unit.unwrap_or('\u{FFFD}'))
        .collect();
    // The reason phrase arrives with the spaces and the null Windows
    // keeps; the Fetch API of the Electron app trims them too.
    Some(
        text.trim_matches(|unit: char| unit.is_whitespace() || unit == '\0')
            .to_string(),
    )
}

/// Every response header as (name, value) pairs — the raw block
/// Windows keeps, split into its lines. The status line (no colon)
/// is skipped; values keep their case, names match loosely.
fn query_headers(handle: Handle) -> Vec<(String, String)> {
    let mut size: u32 = 0;
    // SAFETY: a null buffer asks for the size.
    let ok = unsafe {
        WinHttpQueryHeaders(
            handle,
            WINHTTP_QUERY_RAW_HEADERS_CRLF,
            null(),
            null_mut(),
            &mut size,
            null_mut(),
        )
    };
    if ok == 0 && last_error() != ERROR_INSUFFICIENT_BUFFER {
        return Vec::new();
    }
    let mut buffer = vec![0u16; size as usize / 2 + 1];
    // SAFETY: the buffer holds at least `size` bytes.
    let ok = unsafe {
        WinHttpQueryHeaders(
            handle,
            WINHTTP_QUERY_RAW_HEADERS_CRLF,
            null(),
            buffer.as_mut_ptr() as *mut c_void,
            &mut size,
            null_mut(),
        )
    };
    if ok == 0 {
        return Vec::new();
    }
    let len = (size as usize / 2).min(buffer.len());
    let text: String = char::decode_utf16(buffer[..len].iter().copied())
        .map(|unit| unit.unwrap_or('\u{FFFD}'))
        .collect();
    let mut headers = Vec::new();
    for line in text.split("\r\n") {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::sync::Mutex;

    use cloakiq_core::ai::{ApiKeys, Health};
    use cloakiq_core::catalog::Provider;
    use cloakiq_core::chain::ChainRequest;
    use cloakiq_core::hedge::{stream_with_hedge, HedgeCallbacks, Winner};
    use cloakiq_core::provider::AnswerRequest;

    /// How long a test server holds a connection it must not answer on.
    const HOLD: Duration = Duration::from_secs(10);
    /// How long a test waits for something that must happen.
    const PATIENCE: Duration = Duration::from_secs(10);

    /// What a test server was asked.
    struct Received {
        head: String,
        body: String,
    }

    fn read_request(stream: &mut TcpStream) -> Option<Received> {
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut head = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).ok()? == 0 {
                return None;
            }
            if line == "\r\n" || line == "\n" {
                break;
            }
            head.push_str(&line);
        }
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok()?;
        Some(Received {
            head,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    }

    /// A server on the loopback address that hands every connection to
    /// `handle`, each on its own thread.
    struct Server {
        port: u16,
        stop: Arc<AtomicBool>,
    }

    impl Server {
        fn start(handle: impl Fn(TcpStream, Received) + Send + Sync + 'static) -> Server {
            let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
            let port = listener.local_addr().expect("the port").port();
            let stop = Arc::new(AtomicBool::new(false));
            let done = Arc::clone(&stop);
            let handle = Arc::new(handle);
            thread::spawn(move || {
                for stream in listener.incoming() {
                    if done.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(mut stream) = stream else { break };
                    let handle = Arc::clone(&handle);
                    thread::spawn(move || {
                        let _ = stream.set_nodelay(true);
                        if let Some(request) = read_request(&mut stream) {
                            handle(stream, request);
                        }
                    });
                }
            });
            Server { port, stop }
        }

        fn url(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // Wakes the thread that waits for a connection.
            let _ = TcpStream::connect(("127.0.0.1", self.port));
        }
    }

    fn reply(stream: &mut TcpStream, status: u16, reason: &str, body: &str) {
        write!(
            stream,
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("the reply is sent");
        stream.flush().expect("the reply is out");
    }

    fn start_chunks(stream: &mut TcpStream) {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"
        )
        .expect("the head is sent");
        stream.flush().expect("the head is out");
    }

    fn chunk(stream: &mut TcpStream, text: &str) {
        write!(stream, "{:x}\r\n{text}\r\n", text.len()).expect("the chunk is sent");
        stream.flush().expect("the chunk is out");
    }

    fn end_chunks(stream: &mut TcpStream) {
        write!(stream, "0\r\n\r\n").expect("the end is sent");
        stream.flush().expect("the end is out");
    }

    fn post(url: &str, cancel: &Cancel) -> HttpRequest {
        HttpRequest {
            method: "POST",
            url: url.to_string(),
            headers: vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("Authorization".to_string(), "Bearer k-test".to_string()),
            ],
            body: b"{\"model\":\"m\"}".to_vec(),
            cancel: cancel.clone(),
        }
    }

    /// Reads a whole answer into a string.
    fn read_all(response: &mut dyn Response) -> Result<String, TransportError> {
        let mut text = String::new();
        response.read(&mut |bytes| {
            text.push_str(&String::from_utf8_lossy(bytes));
            true
        })?;
        Ok(text)
    }

    /// A port nothing listens on.
    fn closed_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("the port").port();
        drop(listener);
        port
    }

    #[test]
    fn an_address_is_taken_apart_the_way_winhttp_needs_it() {
        let url = parse_url("https://api.groq.com/openai/v1/chat/completions").expect("a URL");
        assert!(url.secure);
        assert_eq!(url.host, "api.groq.com");
        assert_eq!(url.port, 443);
        assert_eq!(url.target, "/openai/v1/chat/completions");

        let url = parse_url(
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.6-flash:streamGenerateContent?alt=sse",
        )
        .expect("a URL");
        assert_eq!(url.host, "generativelanguage.googleapis.com");
        assert_eq!(
            url.target,
            "/v1beta/models/gemini-3.6-flash:streamGenerateContent?alt=sse"
        );

        let url = parse_url("http://127.0.0.1:8080").expect("a URL");
        assert!(!url.secure);
        assert_eq!(url.port, 8080);
        assert_eq!(url.target, "/");

        let url = parse_url("http://[::1]:9000/a?b#c").expect("a URL");
        assert_eq!(url.host, "[::1]");
        assert_eq!(url.port, 9000);
        assert_eq!(url.target, "/a?b");

        let url = parse_url("https://user:pw@example.com/x").expect("a URL");
        assert_eq!(url.host, "example.com");
        assert_eq!(url.target, "/x");

        let url = parse_url("http://example.com:/x").expect("a URL");
        assert_eq!(url.host, "example.com");
        assert_eq!(url.port, 80);

        assert!(parse_url("ftp://example.com/x").is_none());
        assert!(parse_url("http://example.com:80a/x").is_none());
        assert!(parse_url("http://example.com:99999/x").is_none());
        assert!(parse_url("http://[::1]x/y").is_none());
        assert!(parse_url("https:///x").is_none());
        assert!(parse_url("api.groq.com/x").is_none());
    }

    #[test]
    fn a_whole_body_comes_back_with_its_status() {
        let (seen_tx, seen_rx) = mpsc::channel::<Received>();
        let server = Server::start(move |mut stream, request| {
            let _ = seen_tx.send(request);
            reply(&mut stream, 200, "OK", "hello — 日本語");
        });
        let http = WinHttp::new().expect("a session");
        let mut response = http
            .send(&post(&server.url("/ask"), &Cancel::new()))
            .expect("the request is sent");
        assert_eq!(response.status(), 200);
        assert_eq!(response.status_text(), "OK");
        assert_eq!(
            read_all(response.as_mut()).expect("the body"),
            "hello — 日本語"
        );
        let received = seen_rx.recv_timeout(PATIENCE).expect("the request");
        assert!(
            received.head.starts_with("POST /ask HTTP/1.1\r\n"),
            "{:?}",
            received.head
        );
        assert!(received.head.contains("Authorization: Bearer k-test\r\n"));
        assert!(received.head.contains("Content-Type: application/json\r\n"));
        assert_eq!(received.body, "{\"model\":\"m\"}");
    }

    #[test]
    fn a_request_without_a_body_is_sent_as_a_get() {
        let (seen_tx, seen_rx) = mpsc::channel::<Received>();
        let server = Server::start(move |mut stream, request| {
            let _ = seen_tx.send(request);
            reply(&mut stream, 200, "OK", "{\"data\":{\"label\":\"ok\"}}");
        });
        let http = WinHttp::new().expect("a session");
        // What a key test that only asks what a key may do is sent as.
        let request = HttpRequest {
            method: "GET",
            url: server.url("/v1/auth/key?x=1"),
            headers: vec![("Authorization".to_string(), "Bearer k-test".to_string())],
            body: Vec::new(),
            cancel: Cancel::new(),
        };
        let mut response = http.send(&request).expect("the request is sent");
        assert_eq!(response.status(), 200);
        assert_eq!(
            read_all(response.as_mut()).expect("the body"),
            "{\"data\":{\"label\":\"ok\"}}"
        );
        let received = seen_rx.recv_timeout(PATIENCE).expect("the request");
        assert!(
            received
                .head
                .starts_with("GET /v1/auth/key?x=1 HTTP/1.1\r\n"),
            "{:?}",
            received.head
        );
        assert!(received.head.contains("Authorization: Bearer k-test\r\n"));
        assert_eq!(received.body, "");
    }

    #[test]
    fn a_refusal_comes_back_with_its_status_and_reason() {
        let server = Server::start(|mut stream, _| {
            reply(
                &mut stream,
                429,
                "Too Many Requests",
                "{\"error\":{\"message\":\"rate limit\"}}",
            );
        });
        let http = WinHttp::new().expect("a session");
        let mut response = http
            .send(&post(&server.url("/ask"), &Cancel::new()))
            .expect("the request is sent");
        assert_eq!(response.status(), 429);
        assert_eq!(response.status_text(), "Too Many Requests");
        assert_eq!(
            read_all(response.as_mut()).expect("the body"),
            "{\"error\":{\"message\":\"rate limit\"}}"
        );
    }

    #[test]
    fn a_streamed_answer_arrives_piece_by_piece() {
        let (ack_tx, ack_rx) = mpsc::channel::<()>();
        // Every connection is handled on its own thread, so what a handler
        // holds is shared.
        let ack_rx = Mutex::new(ack_rx);
        let sent = Arc::new(AtomicUsize::new(0));
        let pieces = ["one", "two — 日本語", "three"];
        let server = {
            let sent = Arc::clone(&sent);
            Server::start(move |mut stream, _| {
                start_chunks(&mut stream);
                for piece in pieces {
                    sent.fetch_add(1, Ordering::SeqCst);
                    chunk(&mut stream, piece);
                    // The next piece is not written until the caller has
                    // read this one.
                    ack_rx
                        .lock()
                        .expect("the lock")
                        .recv_timeout(PATIENCE)
                        .expect("the piece is read");
                }
                end_chunks(&mut stream);
            })
        };
        let http = WinHttp::new().expect("a session");
        let mut response = http
            .send(&post(&server.url("/stream"), &Cancel::new()))
            .expect("the request is sent");
        assert_eq!(response.status(), 200);
        let mut seen = Vec::new();
        let mut sent_when_first_seen = 0;
        response
            .read(&mut |bytes| {
                if seen.is_empty() {
                    sent_when_first_seen = sent.load(Ordering::SeqCst);
                }
                seen.push(String::from_utf8_lossy(bytes).into_owned());
                let _ = ack_tx.send(());
                true
            })
            .expect("the answer is read");
        assert_eq!(seen.concat(), "onetwo — 日本語three");
        // The first piece was handed over before the second was written.
        assert_eq!(sent_when_first_seen, 1);
    }

    #[test]
    fn stopping_a_request_ends_the_read_at_once() {
        let server = Server::start(|mut stream, _| {
            start_chunks(&mut stream);
            chunk(&mut stream, "one");
            thread::sleep(HOLD);
        });
        let http = WinHttp::new().expect("a session");
        let cancel = Cancel::new();
        let mut response = http
            .send(&post(&server.url("/stall"), &cancel))
            .expect("the request is sent");
        let (seen_tx, seen_rx) = mpsc::channel::<()>();
        let stopper = {
            let cancel = cancel.clone();
            thread::spawn(move || {
                seen_rx.recv_timeout(PATIENCE).expect("the first piece");
                // Long enough for the read to be waiting for more.
                thread::sleep(Duration::from_millis(50));
                cancel.cancel();
            })
        };
        let started = Instant::now();
        let result = response.read(&mut |_| {
            let _ = seen_tx.send(());
            true
        });
        stopper.join().expect("the stopper ends");
        match result {
            Err(TransportError::Aborted(message)) => assert_eq!(message, ABORTED),
            other => panic!("the read was stopped, got {other:?}"),
        }
        assert!(started.elapsed() < HOLD, "took {:?}", started.elapsed());
    }

    #[test]
    fn a_caller_that_wants_no_more_gets_what_it_has() {
        let server = Server::start(|mut stream, _| {
            start_chunks(&mut stream);
            chunk(&mut stream, "one");
            chunk(&mut stream, "two");
            thread::sleep(HOLD);
        });
        let http = WinHttp::new().expect("a session");
        let mut response = http
            .send(&post(&server.url("/enough"), &Cancel::new()))
            .expect("the request is sent");
        let started = Instant::now();
        let mut seen = Vec::new();
        let result = response.read(&mut |bytes| {
            seen.push(String::from_utf8_lossy(bytes).into_owned());
            false
        });
        assert!(result.is_ok(), "{result:?}");
        // The first piece was handed over, and nothing was asked for after
        // the caller had said it had had enough.
        assert_eq!(seen.len(), 1);
        assert!("onetwo".starts_with(&seen[0]), "{seen:?}");
        assert!(started.elapsed() < HOLD, "took {:?}", started.elapsed());
    }

    #[test]
    fn a_request_that_takes_too_long_times_out() {
        let server = Server::start(|mut stream, _| {
            start_chunks(&mut stream);
            chunk(&mut stream, "one");
            thread::sleep(HOLD);
        });
        let http = WinHttp::with_timeouts(Timeouts {
            total: Duration::from_millis(300),
            ..Timeouts::default()
        })
        .expect("a session");
        let mut response = http
            .send(&post(&server.url("/stall"), &Cancel::new()))
            .expect("the request is sent");
        let started = Instant::now();
        let result = response.read(&mut |_| true);
        match result {
            Err(TransportError::Aborted(message)) => assert_eq!(message, TIMED_OUT),
            other => panic!("the read timed out, got {other:?}"),
        }
        assert!(started.elapsed() < HOLD, "took {:?}", started.elapsed());
    }

    #[test]
    fn stopping_a_request_that_waits_for_the_first_token_ends_the_wait() {
        let server = Server::start(|_stream, _| thread::sleep(HOLD));
        let http = WinHttp::new().expect("a session");
        let cancel = Cancel::new();
        let stopper = {
            let cancel = cancel.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                cancel.cancel();
            })
        };
        let started = Instant::now();
        let result = http.send(&post(&server.url("/silent"), &cancel));
        stopper.join().expect("the stopper ends");
        match result {
            Err(TransportError::Aborted(message)) => assert_eq!(message, ABORTED),
            Err(other) => panic!("the request was stopped, got {other:?}"),
            Ok(_) => panic!("the request was stopped, but it was answered"),
        }
        assert!(started.elapsed() < HOLD, "took {:?}", started.elapsed());
    }

    #[test]
    fn a_server_that_is_not_there_is_an_ordinary_failure() {
        let http = WinHttp::with_timeouts(Timeouts {
            total: Duration::from_secs(5),
            ..Timeouts::default()
        })
        .expect("a session");
        let url = format!("http://127.0.0.1:{}/ask", closed_port());
        match http.send(&post(&url, &Cancel::new())) {
            Err(TransportError::Failed(message)) => {
                assert!(!message.contains("k-test"), "{message}");
            }
            Err(other) => panic!("nothing answered, got {other:?}"),
            Ok(_) => panic!("nothing answered, but the request was sent"),
        }
    }

    #[test]
    fn a_request_that_was_stopped_before_it_went_out_is_not_sent() {
        let server = Server::start(|mut stream, _| reply(&mut stream, 200, "OK", "never"));
        let http = WinHttp::new().expect("a session");
        let request = post(&server.url("/ask"), &Cancel::cancelled());
        match http.send(&request) {
            Err(TransportError::Aborted(message)) => assert_eq!(message, ABORTED),
            Err(other) => panic!("the request was stopped, got {other:?}"),
            Ok(_) => panic!("the request was stopped, but it was sent"),
        }
    }

    #[test]
    fn a_header_with_a_line_break_in_it_is_refused() {
        let http = WinHttp::new().expect("a session");
        let mut request = post(
            &format!("http://127.0.0.1:{}/ask", closed_port()),
            &Cancel::new(),
        );
        request.headers[1].1 = "Bearer k\r\nX-Other: 1".to_string();
        match http.send(&request) {
            Err(TransportError::Failed(message)) => {
                assert!(message.contains("header"), "{message}");
            }
            Err(other) => panic!("the header is refused, got {other:?}"),
            Ok(_) => panic!("the header is refused, but the request was sent"),
        }
    }

    /// Sends every request to one local server, whatever address it was
    /// written for.
    struct Local {
        inner: Arc<WinHttp>,
        base: String,
    }

    impl Http for Local {
        fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError> {
            let mut request = request.clone();
            let url = parse_url(&request.url).ok_or_else(|| {
                TransportError::Failed("the address is not an HTTP or HTTPS URL".to_string())
            })?;
            request.url = format!("{}{}", self.base, url.target);
            self.inner.send(&request)
        }
    }

    fn gemini_chunk(text: &str) -> String {
        format!("data: {{\"candidates\":[{{\"content\":{{\"parts\":[{{\"text\":\"{text}\"}}]}}}}]}}\n\n")
    }

    #[test]
    fn the_hedge_stops_the_request_that_lost() {
        let server = Server::start(|mut stream, request| {
            if request.head.starts_with("POST /openai/") {
                // The chosen provider says nothing at all.
                start_chunks(&mut stream);
                thread::sleep(HOLD);
            } else {
                assert!(
                    request.head.starts_with("POST /v1beta/"),
                    "{:?}",
                    request.head
                );
                start_chunks(&mut stream);
                chunk(&mut stream, &gemini_chunk("fast one"));
                chunk(&mut stream, &gemini_chunk("fast two"));
                end_chunks(&mut stream);
            }
        });
        let http: Arc<dyn Http + Send + Sync> = Arc::new(Local {
            inner: Arc::new(WinHttp::new().expect("a session")),
            base: format!("http://127.0.0.1:{}", server.port),
        });
        let keys: ApiKeys = Provider::ALL
            .iter()
            .map(|provider| (*provider, format!("k-{}", provider.name())))
            .collect();
        let answer = AnswerRequest {
            prompt: "Q".to_string(),
            model: "openai/gpt-oss-120b".to_string(),
            ..AnswerRequest::default()
        };
        let request = ChainRequest {
            primary: Provider::Groq,
            answer: &answer,
            keys: &keys,
            enabled: true,
            speed: None,
            speed_at: None,
            now: 0.0,
            cancel: Cancel::new(),
        };
        let mut health = Health::new();
        let mut chunks = Vec::new();
        let mut winner: Option<Winner> = None;
        let started = Instant::now();
        let result = stream_with_hedge(
            http,
            &request,
            &mut health,
            Duration::from_millis(100),
            &mut HedgeCallbacks {
                on_attempt: &mut |_| {},
                on_fallback: &mut |_| {},
                on_hedge: &mut |_| {},
                on_winner: &mut |won| winner = Some(won.clone()),
                on_text: &mut |text| {
                    chunks.push(text.to_string());
                    true
                },
            },
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(chunks, ["fast one", "fast two"]);
        assert_eq!(winner.map(|winner| winner.provider), Some(Provider::Gemini));
        // The losing request was stopped, not waited for.
        assert!(started.elapsed() < HOLD, "took {:?}", started.elapsed());
    }
}
