//! The WebSocket the speech stream runs on, on Windows' own HTTP stack.
//!
//! `cloakiq-audio::session` runs the conversation and says what a socket
//! must do; this module is that socket, on `winhttp.dll`. As with the HTTP
//! transport, the proxy settings, the TLS versions and the certificate
//! store are the ones Windows itself uses, and the workspace keeps its
//! promise of no third-party dependency.
//!
//! WinHTTP's WebSocket gives no way to wait with a limit: a receive waits
//! for the server for as long as the server is silent, which is most of
//! the time on a stream that only speaks when someone does, and a send
//! waits when the connection has stalled. So neither is done on the thread
//! that asked. A reader thread and a writer thread do all of the talking
//! to Windows, and the session thread only hands messages over and waits
//! for them with the timeout it was given.
//!
//! Closing takes the same care. Windows allows one send and one receive
//! on a socket at the same time, but a handle may not be closed while
//! either is in progress, and a receive that is waiting cannot be
//! cancelled. So closing sends a close frame - on the send side, which is
//! allowed during a receive - and the server answers with one of its own,
//! which ends the receive that was waiting. Only then is the handle
//! closed. A server that does not answer is given up on after
//! [`CLOSE_WAIT`]: whoever is still in a Windows call keeps the handles
//! and closes them when that call finally returns.
//!
//! The calls are compiled on Windows only.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use cloakiq_audio::socket::{Connector, Message, Socket, SocketError};

use crate::http::{last_error, ms, parse_url, query_status, wide, Url};

type Handle = *mut c_void;

/// Use the proxy settings Windows is configured with.
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
/// The connection is TLS.
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
/// Ask for the connection to become a WebSocket. Takes no value.
const WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET: u32 = 114;

/// A whole binary message, or the last part of one.
const BINARY_MESSAGE: u32 = 0;
/// Part of a binary message.
const BINARY_FRAGMENT: u32 = 1;
/// A whole UTF-8 message, or the last part of one.
const UTF8_MESSAGE: u32 = 2;
/// Part of a UTF-8 message.
const UTF8_FRAGMENT: u32 = 3;
/// The server's close frame.
const CLOSE_FRAME: u32 = 4;

/// A normal closure, as RFC 6455 defines it.
const SUCCESS_CLOSE_STATUS: u16 = 1000;

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_OPERATION: u32 = 1307;
const ERROR_WINHTTP_TIMEOUT: u32 = 12_002;
const ERROR_WINHTTP_NAME_NOT_RESOLVED: u32 = 12_007;
const ERROR_WINHTTP_CANNOT_CONNECT: u32 = 12_029;
const ERROR_WINHTTP_CONNECTION_ERROR: u32 = 12_030;
const ERROR_WINHTTP_INVALID_SERVER_RESPONSE: u32 = 12_152;
const ERROR_WINHTTP_SECURE_FAILURE: u32 = 12_175;

/// How much of a message is read from Windows at a time.
const RECEIVE_BUFFER: usize = 64 * 1024;
/// The largest message that is put together. An engine's answers are a few
/// thousand characters; anything near this is not one.
const MAX_MESSAGE: usize = 4 * 1024 * 1024;
/// How much may wait to be sent: about half a minute of audio. A stream
/// that falls this far behind is not going to catch up.
const MAX_QUEUED: usize = 1024 * 1024;

/// How long closing waits for the server to answer the close frame.
pub const CLOSE_WAIT: Duration = Duration::from_secs(3);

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
    fn WinHttpSetOption(
        handle: Handle,
        option: u32,
        buffer: *const c_void,
        buffer_length: u32,
    ) -> i32;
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
    fn WinHttpWebSocketCompleteUpgrade(request: Handle, context: usize) -> Handle;
    fn WinHttpWebSocketSend(socket: Handle, kind: u32, buffer: *const c_void, length: u32) -> u32;
    fn WinHttpWebSocketReceive(
        socket: Handle,
        buffer: *mut c_void,
        length: u32,
        read: *mut u32,
        kind: *mut u32,
    ) -> u32;
    fn WinHttpWebSocketShutdown(
        socket: Handle,
        status: u16,
        reason: *const c_void,
        reason_length: u32,
    ) -> u32;
    fn WinHttpSetTimeouts(
        handle: Handle,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
}

/// How long each step of opening a socket may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handshake {
    /// Finding the address of the host.
    pub resolve: Duration,
    /// Opening the connection.
    pub connect: Duration,
    /// Sending the request.
    pub send: Duration,
    /// Waiting for the server's answer.
    pub receive: Duration,
}

impl Default for Handshake {
    fn default() -> Handshake {
        Handshake {
            resolve: Duration::from_secs(10),
            connect: Duration::from_secs(10),
            send: Duration::from_secs(30),
            receive: Duration::from_secs(30),
        }
    }
}

/// Opens the WebSockets the speech stream runs on.
#[derive(Debug, Clone, Copy, Default)]
pub struct WinHttpConnector {
    handshake: Handshake,
}

impl WinHttpConnector {
    /// A connector with the default limits.
    pub fn new() -> WinHttpConnector {
        WinHttpConnector {
            handshake: Handshake::default(),
        }
    }

    /// A connector whose handshake must be over within these limits.
    pub fn with_handshake(handshake: Handshake) -> WinHttpConnector {
        WinHttpConnector { handshake }
    }

    /// Opens one socket. The error is shown to the user as it is.
    pub fn open(&mut self, url: &str, api_key: &str) -> Result<WinHttpSocket, String> {
        let url =
            websocket_url(url).ok_or_else(|| "the address is not a WebSocket URL".to_string())?;
        if !is_token(api_key) {
            return Err("the Deepgram API key holds characters that cannot be sent".to_string());
        }
        // SAFETY: every string handed to Windows is null-terminated and
        // outlives its call, and every handle is owned by `Handles`, which
        // closes whatever was opened if a later step fails.
        let handles = Arc::new(unsafe { self.handshake(&url, api_key) }?);
        let state = Arc::new(Shared {
            inner: Mutex::new(Inner {
                open: true,
                reader_done: false,
                writer_done: false,
                queued: 0,
                failure: None,
            }),
            changed: Condvar::new(),
        });
        let (incoming, incoming_rx) = mpsc::channel();
        let (outgoing, outgoing_rx) = mpsc::channel();
        let spawn = |name: &str, body: Box<dyn FnOnce() + Send>| {
            thread::Builder::new()
                .name(name.to_string())
                .spawn(body)
                .map_err(|error| format!("the stream could not be started: {error}"))
        };
        let reader = {
            let handles = Arc::clone(&handles);
            let state = Arc::clone(&state);
            let incoming = incoming.clone();
            spawn(
                "cloakiq-websocket-read",
                Box::new(move || read(&handles, &state, &incoming)),
            )?
        };
        let writer = {
            let handles = Arc::clone(&handles);
            let state = Arc::clone(&state);
            spawn(
                "cloakiq-websocket-write",
                Box::new(move || write(&handles, &state, outgoing_rx, &incoming)),
            )
        };
        let writer = match writer {
            Ok(writer) => writer,
            Err(error) => {
                // The reader is told to stop; it keeps the handles until
                // Windows ends the receive it may be in.
                state.lock().open = false;
                return Err(error);
            }
        };
        Ok(WinHttpSocket {
            handles: Some(handles),
            state,
            outgoing: Some(outgoing),
            incoming: incoming_rx,
            reader: Some(reader),
            writer: Some(writer),
            ended: None,
            closed: false,
        })
    }

    /// Does the HTTP part: connect, ask for the upgrade, and take the
    /// socket Windows hands back.
    unsafe fn handshake(&self, url: &Url, api_key: &str) -> Result<Handles, String> {
        let agent = wide(&format!("CloakIQ/{}", env!("CARGO_PKG_VERSION")));
        let session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if session.is_null() {
            return Err(describe(last_error()));
        }
        let mut handles = Handles {
            session: session as usize,
            connection: 0,
            request: 0,
            socket: 0,
        };
        WinHttpSetTimeouts(
            session,
            ms(self.handshake.resolve),
            ms(self.handshake.connect),
            ms(self.handshake.send),
            ms(self.handshake.receive),
        );
        let host = wide(&url.host);
        let connection = WinHttpConnect(session, host.as_ptr(), url.port, 0);
        if connection.is_null() {
            return Err(describe(last_error()));
        }
        handles.connection = connection as usize;
        let verb = wide("GET");
        let target = wide(&url.target);
        let request = WinHttpOpenRequest(
            connection,
            verb.as_ptr(),
            target.as_ptr(),
            null(),
            null(),
            null(),
            if url.secure { WINHTTP_FLAG_SECURE } else { 0 },
            0,
        );
        if request.is_null() {
            return Err(describe(last_error()));
        }
        handles.request = request as usize;
        if WinHttpSetOption(request, WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, null(), 0) == 0 {
            return Err(describe(last_error()));
        }
        // The browser cannot set headers on a WebSocket, so the Electron
        // app passes the key as a sub-protocol. This sends the same
        // request.
        let headers = wide(&format!("Sec-WebSocket-Protocol: token, {api_key}\r\n"));
        if WinHttpSendRequest(
            request,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            null(),
            0,
            0,
            0,
        ) == 0
        {
            return Err(describe(last_error()));
        }
        if WinHttpReceiveResponse(request, null_mut()) == 0 {
            return Err(describe(last_error()));
        }
        let status = query_status(request).unwrap_or(0);
        if status != 101 {
            return Err(format!("the server refused the WebSocket (HTTP {status})"));
        }
        let socket = WinHttpWebSocketCompleteUpgrade(request, 0);
        if socket.is_null() {
            return Err(describe(last_error()));
        }
        handles.socket = socket as usize;
        // The request has become the socket.
        WinHttpCloseHandle(request);
        handles.request = 0;
        Ok(handles)
    }
}

impl Connector for WinHttpConnector {
    fn connect(&mut self, url: &str, api_key: &str) -> Result<Box<dyn Socket + Send>, String> {
        Ok(Box::new(self.open(url, api_key)?))
    }
}

/// The handles of one socket. Windows is told about them when the last
/// thread that may still be using them lets go.
struct Handles {
    session: usize,
    connection: usize,
    request: usize,
    socket: usize,
}

impl Drop for Handles {
    fn drop(&mut self) {
        for handle in [self.socket, self.request, self.connection, self.session] {
            if handle != 0 {
                // SAFETY: a handle this app owns, closed once and never
                // used again: no thread is in a call on it, or it would
                // still hold this.
                unsafe {
                    WinHttpCloseHandle(handle as Handle);
                }
            }
        }
    }
}

/// What the two threads and the socket agree on.
struct Shared {
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Inner {
    /// False from the moment closing begins.
    open: bool,
    /// The reader has stopped for good.
    reader_done: bool,
    /// The writer has stopped for good.
    writer_done: bool,
    /// The bytes handed to the writer and not yet taken by it.
    queued: usize,
    /// Why a send failed, once one has.
    failure: Option<String>,
}

/// What the threads hand to the socket.
enum Incoming {
    Message(Message),
    /// The stream is over: the server closed it, or it was closed here.
    Closed(String),
    /// Windows reported a failure.
    Failed(String),
}

/// What the socket hands to the writer.
enum Outgoing {
    Message(Message),
    /// Say goodbye and stop.
    Close,
}

/// An open WebSocket.
pub struct WinHttpSocket {
    handles: Option<Arc<Handles>>,
    state: Arc<Shared>,
    outgoing: Option<Sender<Outgoing>>,
    incoming: Receiver<Incoming>,
    reader: Option<thread::JoinHandle<()>>,
    writer: Option<thread::JoinHandle<()>>,
    /// Why the stream ended, once it has.
    ended: Option<SocketError>,
    closed: bool,
}

impl Socket for WinHttpSocket {
    fn send(&mut self, message: Message) -> Result<(), SocketError> {
        if let Some(error) = &self.ended {
            return Err(error.clone());
        }
        if self.closed {
            return Err(SocketError::Closed("the stream was closed".to_string()));
        }
        let length = match &message {
            Message::Text(text) => text.len(),
            Message::Binary(bytes) => bytes.len(),
        };
        {
            let mut inner = self.state.lock();
            if let Some(reason) = &inner.failure {
                return Err(SocketError::Failed(reason.clone()));
            }
            if inner.reader_done {
                return Err(SocketError::Closed("the stream has ended".to_string()));
            }
            if inner.queued + length > MAX_QUEUED {
                return Err(SocketError::Failed(
                    "the stream is not keeping up".to_string(),
                ));
            }
            inner.queued += length;
        }
        let Some(outgoing) = &self.outgoing else {
            return Err(SocketError::Closed("the stream was closed".to_string()));
        };
        if outgoing.send(Outgoing::Message(message)).is_err() {
            // The writer is gone; nothing is waiting for it any more.
            let mut inner = self.state.lock();
            inner.queued = inner.queued.saturating_sub(length);
            return Err(SocketError::Closed("the stream has ended".to_string()));
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Result<Option<Message>, SocketError> {
        if let Some(error) = &self.ended {
            return Err(error.clone());
        }
        if self.closed {
            return Err(SocketError::Closed("the stream was closed".to_string()));
        }
        let ended = match self.incoming.recv_timeout(timeout) {
            Ok(Incoming::Message(message)) => return Ok(Some(message)),
            Ok(Incoming::Closed(reason)) => SocketError::Closed(reason),
            Ok(Incoming::Failed(reason)) => SocketError::Failed(reason),
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            Err(RecvTimeoutError::Disconnected) => {
                SocketError::Closed("the stream has ended".to_string())
            }
        };
        self.ended = Some(ended.clone());
        Err(ended)
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        // Nothing new is accepted from here on, and the writer is told to
        // say goodbye once whatever it is sending has gone out.
        self.state.lock().open = false;
        if let Some(outgoing) = self.outgoing.take() {
            let _ = outgoing.send(Outgoing::Close);
        }
        let done = {
            let inner = self.state.lock();
            let (inner, _) = self
                .state
                .changed
                .wait_timeout_while(inner, CLOSE_WAIT, |inner| {
                    !(inner.reader_done && inner.writer_done)
                })
                .unwrap_or_else(PoisonError::into_inner);
            inner.reader_done && inner.writer_done
        };
        if done {
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
            if let Some(writer) = self.writer.take() {
                let _ = writer.join();
            }
        }
        // Both threads are finished, so this is the last one holding the
        // handles and it closes them now. Otherwise they stay with whoever
        // is still in a Windows call, until that call returns.
        self.handles = None;
    }
}

impl Drop for WinHttpSocket {
    fn drop(&mut self) {
        self.close();
    }
}

/// Reads what the server sends, for as long as the stream is open.
fn read(handles: &Arc<Handles>, state: &Arc<Shared>, incoming: &Sender<Incoming>) {
    let mut buffer = vec![0u8; RECEIVE_BUFFER];
    let mut message: Vec<u8> = Vec::new();
    loop {
        if !state.lock().open {
            break;
        }
        let mut read = 0u32;
        let mut kind = 0u32;
        // SAFETY: the handle is kept alive by `handles` for as long as this
        // thread runs, and the buffer is `RECEIVE_BUFFER` bytes long.
        let code = unsafe {
            WinHttpWebSocketReceive(
                handles.socket as Handle,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len() as u32,
                &mut read,
                &mut kind,
            )
        };
        let closing = !state.lock().open;
        if code != 0 {
            let (event, reason) = if closing {
                (true, "the stream was closed".to_string())
            } else {
                (false, describe(code))
            };
            let _ = incoming.send(if event {
                Incoming::Closed(reason)
            } else {
                Incoming::Failed(reason)
            });
            break;
        }
        let piece = &buffer[..read as usize];
        match kind {
            BINARY_MESSAGE | UTF8_MESSAGE | BINARY_FRAGMENT | UTF8_FRAGMENT => {
                if message.len() + piece.len() > MAX_MESSAGE {
                    let _ = incoming.send(Incoming::Failed(
                        "the server sent a message that is too large".to_string(),
                    ));
                    break;
                }
                message.extend_from_slice(piece);
                if matches!(kind, BINARY_FRAGMENT | UTF8_FRAGMENT) {
                    continue;
                }
                let whole = std::mem::take(&mut message);
                let sent = if kind == UTF8_MESSAGE {
                    match String::from_utf8(whole) {
                        Ok(text) => incoming.send(Incoming::Message(Message::Text(text))),
                        Err(_) => incoming.send(Incoming::Failed(
                            "the server sent text that is not UTF-8".to_string(),
                        )),
                    }
                } else {
                    incoming.send(Incoming::Message(Message::Binary(whole)))
                };
                if sent.is_err() {
                    break;
                }
            }
            CLOSE_FRAME => {
                let _ = incoming.send(Incoming::Closed("the server closed the stream".to_string()));
                break;
            }
            _ => {
                let _ = incoming.send(Incoming::Failed(format!(
                    "the server sent a frame this app does not know (type {kind})"
                )));
                break;
            }
        }
    }
    state.lock().reader_done = true;
    state.changed.notify_all();
}

/// Sends what the socket hands over, in order, until it says goodbye.
fn write(
    handles: &Arc<Handles>,
    state: &Arc<Shared>,
    outgoing: Receiver<Outgoing>,
    incoming: &Sender<Incoming>,
) {
    let mut failure = None;
    while let Ok(item) = outgoing.recv() {
        let (kind, bytes) = match item {
            Outgoing::Message(Message::Text(text)) => (UTF8_MESSAGE, text.into_bytes()),
            Outgoing::Message(Message::Binary(bytes)) => (BINARY_MESSAGE, bytes),
            Outgoing::Close => {
                // The send side only: this may run while the reader waits.
                // SAFETY: the handle is kept alive by `handles`.
                unsafe {
                    WinHttpWebSocketShutdown(
                        handles.socket as Handle,
                        SUCCESS_CLOSE_STATUS,
                        null(),
                        0,
                    );
                }
                break;
            }
        };
        let length = bytes.len();
        let open = {
            let mut inner = state.lock();
            inner.queued = inner.queued.saturating_sub(length);
            inner.open
        };
        // Closing drops what has not gone out yet.
        if !open {
            continue;
        }
        let Ok(length) = u32::try_from(length) else {
            failure = Some("the message is too large to send".to_string());
            break;
        };
        // SAFETY: the handle is kept alive by `handles`, and `length` bytes
        // of `bytes` are read. An empty message reads nothing.
        let code = unsafe {
            WinHttpWebSocketSend(
                handles.socket as Handle,
                kind,
                bytes.as_ptr() as *const c_void,
                length,
            )
        };
        if code != 0 {
            failure = Some(describe(code));
            break;
        }
    }
    {
        let mut inner = state.lock();
        if let Some(reason) = &failure {
            inner.failure = Some(reason.clone());
        }
        inner.writer_done = true;
    }
    state.changed.notify_all();
    if let Some(reason) = failure {
        let _ = incoming.send(Incoming::Failed(reason));
    }
}

/// A Windows error in words a user can read. It never holds an address, a
/// key or a message.
fn describe(code: u32) -> String {
    let text = match code {
        ERROR_INVALID_OPERATION => "the stream is already closed",
        ERROR_INVALID_PARAMETER => "the stream was given something it cannot send",
        ERROR_WINHTTP_NAME_NOT_RESOLVED => "the host name could not be resolved",
        ERROR_WINHTTP_CANNOT_CONNECT => "the connection to the server failed",
        ERROR_WINHTTP_CONNECTION_ERROR => "the connection to the server was lost",
        ERROR_WINHTTP_INVALID_SERVER_RESPONSE => {
            "the server sent something that is not a WebSocket message"
        }
        ERROR_WINHTTP_SECURE_FAILURE => "the secure connection could not be made",
        ERROR_WINHTTP_TIMEOUT => "the connection timed out",
        _ => return format!("Windows error {code}"),
    };
    text.to_string()
}

/// The address as WinHTTP wants it: `ws` and `wss` are HTTP and HTTPS.
fn websocket_url(url: &str) -> Option<Url> {
    let (scheme, rest) = url.split_once("://")?;
    let http = match scheme.to_ascii_lowercase().as_str() {
        "ws" => "http",
        "wss" => "https",
        _ => return None,
    };
    parse_url(&format!("{http}://{rest}"))
}

/// Whether a string may be sent as a WebSocket sub-protocol: the `token`
/// production of RFC 6455, which is what a browser accepts.
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::time::Instant;

    /// What the test server answers to the upgrade request.
    enum Answer {
        /// `101 Switching Protocols`, as a WebSocket server must.
        Upgrade,
        /// An ordinary HTTP answer with this status.
        Status(u16),
        /// Nothing at all.
        Silence,
    }

    /// The server end of one connection.
    struct Peer {
        stream: BufReader<TcpStream>,
    }

    impl Peer {
        fn out(&mut self) -> &mut TcpStream {
            self.stream.get_mut()
        }

        /// One frame, as a server sends it: never masked.
        fn frame(&mut self, opcode: u8, payload: &[u8], fin: bool) {
            let mut head = vec![(if fin { 0x80 } else { 0 }) | opcode];
            match payload.len() {
                len if len < 126 => head.push(len as u8),
                len if len <= u16::MAX as usize => {
                    head.push(126);
                    head.extend_from_slice(&(len as u16).to_be_bytes());
                }
                len => {
                    head.push(127);
                    head.extend_from_slice(&(len as u64).to_be_bytes());
                }
            }
            self.out().write_all(&head).expect("the frame head");
            self.out().write_all(payload).expect("the frame");
            self.out().flush().expect("the frame");
        }

        fn text(&mut self, text: &str) {
            self.frame(0x1, text.as_bytes(), true);
        }

        fn binary(&mut self, bytes: &[u8]) {
            self.frame(0x2, bytes, true);
        }

        /// One message in several frames, as a server may send it.
        fn pieces(&mut self, parts: &[&[u8]], text: bool) {
            for (at, part) in parts.iter().enumerate() {
                let opcode = if at == 0 {
                    if text {
                        0x1
                    } else {
                        0x2
                    }
                } else {
                    0x0
                };
                self.frame(opcode, part, at + 1 == parts.len());
            }
        }

        /// The close frame of a server that is going away.
        fn close(&mut self) {
            self.frame(0x8, &1000u16.to_be_bytes(), true);
        }

        /// The next frame from the client: its opcode, whether it ends a
        /// message, and its bytes.
        fn frame_from_client(&mut self) -> Option<(u8, bool, Vec<u8>)> {
            let mut head = [0u8; 2];
            self.stream.read_exact(&mut head).ok()?;
            let fin = head[0] & 0x80 != 0;
            let opcode = head[0] & 0x0f;
            let masked = head[1] & 0x80 != 0;
            let mut len = (head[1] & 0x7f) as usize;
            if len == 126 {
                let mut bytes = [0u8; 2];
                self.stream.read_exact(&mut bytes).ok()?;
                len = u16::from_be_bytes(bytes) as usize;
            } else if len == 127 {
                let mut bytes = [0u8; 8];
                self.stream.read_exact(&mut bytes).ok()?;
                len = u64::from_be_bytes(bytes) as usize;
            }
            let mut mask = [0u8; 4];
            if masked {
                self.stream.read_exact(&mut mask).ok()?;
            }
            let mut payload = vec![0u8; len];
            self.stream.read_exact(&mut payload).ok()?;
            // A client that does not mask its frames is not one.
            assert!(masked, "the client masked its frame");
            for (at, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[at % 4];
            }
            Some((opcode, fin, payload))
        }

        /// The next message from the client: 1 for text, 2 for binary, and
        /// its bytes. `None` when the client closed instead.
        fn message(&mut self) -> Option<(u8, Vec<u8>)> {
            let mut kind = 0;
            let mut whole = Vec::new();
            loop {
                let (opcode, fin, payload) = self.frame_from_client()?;
                match opcode {
                    0x1 | 0x2 if kind == 0 => {
                        kind = opcode;
                        whole = payload;
                    }
                    0x0 => whole.extend_from_slice(&payload),
                    _ => return None,
                }
                if fin {
                    return Some((kind, whole));
                }
            }
        }

        /// Waits for the client's close frame.
        fn close_from_client(&mut self) -> bool {
            matches!(self.frame_from_client(), Some((0x8, _, _)))
        }

        fn hang_up(&mut self) {
            let _ = self.out().shutdown(Shutdown::Both);
        }
    }

    /// A WebSocket server for one connection, on a port of this machine.
    struct Server {
        port: u16,
        /// The request the client sent.
        request: Receiver<String>,
        /// Sent when the server's script is over.
        done: Receiver<()>,
    }

    /// Starts a server that answers the upgrade and then runs `script`.
    fn serve<F>(answer: Answer, script: F) -> Server
    where
        F: FnOnce(&mut Peer) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("the port").port();
        let (request_tx, request) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut peer = Peer {
                stream: BufReader::new(stream),
            };
            let mut head = String::new();
            loop {
                let mut line = String::new();
                match peer.stream.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
                head.push_str(&line);
            }
            let _ = request_tx.send(head.clone());
            match answer {
                Answer::Upgrade => {
                    let key = header(&head, "sec-websocket-key").unwrap_or_default();
                    let accept = base64(&sha1(
                        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
                    ));
                    let response = format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    );
                    if peer.out().write_all(response.as_bytes()).is_err() {
                        return;
                    }
                    let _ = peer.out().flush();
                    script(&mut peer);
                }
                Answer::Status(status) => {
                    let response = format!(
                        "HTTP/1.1 {status} Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = peer.out().write_all(response.as_bytes());
                    let _ = peer.out().flush();
                }
                Answer::Silence => thread::sleep(Duration::from_secs(30)),
            }
            let _ = done_tx.send(());
        });
        Server {
            port,
            request,
            done,
        }
    }

    fn url(server: &Server) -> String {
        format!("ws://127.0.0.1:{}/listen?model=nova-2", server.port)
    }

    fn open(server: &Server) -> WinHttpSocket {
        WinHttpConnector::new()
            .open(&url(server), "abc123")
            .expect("a socket")
    }

    /// The next message, with a limit that only a broken stream exceeds.
    fn next(socket: &mut WinHttpSocket) -> Message {
        socket
            .receive(Duration::from_secs(20))
            .expect("a message")
            .expect("a message in time")
    }

    /// The value of a header, whatever case it was sent in.
    fn header(head: &str, name: &str) -> Option<String> {
        head.lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_string())
    }

    fn sha1(data: &[u8]) -> [u8; 20] {
        let mut state: [u32; 5] = [
            0x6745_2301,
            0xEFCD_AB89,
            0x98BA_DCFE,
            0x1032_5476,
            0xC3D2_E1F0,
        ];
        let mut message = data.to_vec();
        let bits = (data.len() as u64) * 8;
        message.push(0x80);
        while message.len() % 64 != 56 {
            message.push(0);
        }
        message.extend_from_slice(&bits.to_be_bytes());
        for chunk in message.as_chunks::<64>().0 {
            let mut words = [0u32; 80];
            for (at, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
                words[at] = u32::from_be_bytes(*word);
            }
            for at in 16..80 {
                words[at] = (words[at - 3] ^ words[at - 8] ^ words[at - 14] ^ words[at - 16])
                    .rotate_left(1);
            }
            let [mut a, mut b, mut c, mut d, mut e] = state;
            for (at, word) in words.iter().enumerate() {
                let (f, k) = match at {
                    0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                    20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                    40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                    _ => (b ^ c ^ d, 0xCA62_C1D6),
                };
                let mixed = a
                    .rotate_left(5)
                    .wrapping_add(f)
                    .wrapping_add(e)
                    .wrapping_add(k)
                    .wrapping_add(*word);
                e = d;
                d = c;
                c = b.rotate_left(30);
                b = a;
                a = mixed;
            }
            for (slot, value) in state.iter_mut().zip([a, b, c, d, e]) {
                *slot = slot.wrapping_add(value);
            }
        }
        let mut digest = [0u8; 20];
        for (at, word) in state.iter().enumerate() {
            digest[at * 4..at * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        digest
    }

    fn base64(data: &[u8]) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let bytes = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let bits = (bytes[0] as u32) << 16 | (bytes[1] as u32) << 8 | bytes[2] as u32;
            out.push(ALPHABET[(bits >> 18) as usize & 63] as char);
            out.push(ALPHABET[(bits >> 12) as usize & 63] as char);
            out.push(if chunk.len() > 1 {
                ALPHABET[(bits >> 6) as usize & 63] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                ALPHABET[bits as usize & 63] as char
            } else {
                '='
            });
        }
        out
    }

    #[test]
    fn the_test_server_hashes_like_the_ones_the_protocol_names() {
        // The examples of RFC 3174 and RFC 4648.
        let digest = sha1(b"abc");
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn the_address_must_be_a_websocket_url() {
        for address in [
            "http://127.0.0.1:1/listen",
            "https://api.deepgram.com/v1/listen",
            "api.deepgram.com",
            "wss://",
            "",
        ] {
            let error = WinHttpConnector::new()
                .open(address, "abc123")
                .err()
                .expect("an error");
            assert!(error.contains("WebSocket URL"), "{address}: {error}");
        }
        let url = websocket_url("wss://api.deepgram.com/v1/listen?model=nova-2").expect("a URL");
        assert!(url.secure);
        assert_eq!(url.host, "api.deepgram.com");
        assert_eq!(url.port, 443);
        assert_eq!(url.target, "/v1/listen?model=nova-2");
        let url = websocket_url("WS://127.0.0.1:8080").expect("a URL");
        assert!(!url.secure);
        assert_eq!(url.port, 8080);
        assert_eq!(url.target, "/");
    }

    #[test]
    fn the_key_must_be_a_token() {
        for key in ["", "has space", "a,b", "a\r\nb", "caf\u{e9}", "a/b"] {
            let error = WinHttpConnector::new()
                .open("wss://api.deepgram.com/v1/listen", key)
                .err()
                .expect("an error");
            assert!(error.contains("API key"), "{key:?}: {error}");
        }
        assert!(is_token("0123456789abcdef"));
        assert!(is_token("a-b_c.d~e"));
    }

    #[test]
    fn a_handshake_that_looks_like_a_websocket_opens_the_stream() {
        let server = serve(Answer::Upgrade, |_| {});
        let mut socket = open(&server);
        let request = server
            .request
            .recv_timeout(Duration::from_secs(20))
            .expect("a request");
        let first = request.lines().next().unwrap_or("");
        assert_eq!(first, "GET /listen?model=nova-2 HTTP/1.1");
        // The key goes out the way the Electron app sends it.
        assert_eq!(
            header(&request, "sec-websocket-protocol").as_deref(),
            Some("token, abc123")
        );
        // And Windows sends the rest of what a WebSocket handshake is.
        assert_eq!(
            header(&request, "upgrade")
                .map(|value| value.to_ascii_lowercase())
                .as_deref(),
            Some("websocket")
        );
        assert_eq!(
            header(&request, "sec-websocket-version").as_deref(),
            Some("13")
        );
        assert!(header(&request, "sec-websocket-key").is_some());
        socket.close();
    }

    #[test]
    fn messages_go_out_and_come_back() {
        let (heard_tx, heard) = mpsc::channel();
        let server = serve(Answer::Upgrade, move |peer| {
            let mut seen = Vec::new();
            for _ in 0..2 {
                seen.push(peer.message().expect("a message"));
            }
            let _ = heard_tx.send(seen);
            peer.text("{\"type\":\"Results\"}");
            peer.binary(&[1, 2, 3]);
            peer.close_from_client();
        });
        let mut socket = open(&server);
        socket
            .send(Message::Text("{\"type\":\"KeepAlive\"}".to_string()))
            .expect("the keepalive");
        socket
            .send(Message::Binary(vec![7, 0, 8, 0]))
            .expect("the frame");
        assert_eq!(
            next(&mut socket),
            Message::Text("{\"type\":\"Results\"}".to_string())
        );
        assert_eq!(next(&mut socket), Message::Binary(vec![1, 2, 3]));
        assert_eq!(
            socket
                .receive(Duration::from_millis(50))
                .expect("nothing yet"),
            None
        );
        socket.close();

        let seen = heard
            .recv_timeout(Duration::from_secs(20))
            .expect("what the server read");
        assert_eq!(
            seen,
            vec![
                (1, b"{\"type\":\"KeepAlive\"}".to_vec()),
                (2, vec![7, 0, 8, 0])
            ]
        );
        server
            .done
            .recv_timeout(Duration::from_secs(20))
            .expect("the server finished");
    }

    #[test]
    fn a_message_split_into_frames_arrives_whole() {
        let server = serve(Answer::Upgrade, |peer| {
            peer.pieces(&[b"{\"type\":", b"\"Results\"", b"}"], true);
            peer.pieces(&[&[1, 2], &[3, 4, 5]], false);
            peer.pieces(&[b"", b"alone"], true);
            peer.close_from_client();
        });
        let mut socket = open(&server);
        assert_eq!(
            next(&mut socket),
            Message::Text("{\"type\":\"Results\"}".to_string())
        );
        assert_eq!(next(&mut socket), Message::Binary(vec![1, 2, 3, 4, 5]));
        assert_eq!(next(&mut socket), Message::Text("alone".to_string()));
        socket.close();
    }

    #[test]
    fn a_message_larger_than_one_read_arrives_whole() {
        let big: Vec<u8> = (0..300_000u32).map(|at| (at % 251) as u8).collect();
        let expected = big.clone();
        let long = "x".repeat(200_000);
        let expected_text = long.clone();
        let server = serve(Answer::Upgrade, move |peer| {
            peer.binary(&expected);
            peer.text(&expected_text);
            peer.close_from_client();
        });
        let mut socket = open(&server);
        assert_eq!(next(&mut socket), Message::Binary(big));
        assert_eq!(next(&mut socket), Message::Text(long));
        socket.close();
    }

    #[test]
    fn the_server_closing_ends_the_stream() {
        let server = serve(Answer::Upgrade, |peer| {
            peer.close();
            peer.close_from_client();
        });
        let mut socket = open(&server);
        match socket.receive(Duration::from_secs(20)) {
            Err(SocketError::Closed(reason)) => assert!(reason.contains("closed"), "{reason}"),
            other => panic!("expected a closed stream, got {other:?}"),
        }
        // The end is remembered.
        assert!(matches!(
            socket.receive(Duration::from_millis(10)),
            Err(SocketError::Closed(_))
        ));
        assert!(socket.send(Message::Text("x".to_string())).is_err());
        socket.close();
    }

    #[test]
    fn closing_while_a_receive_is_waiting_ends_it() {
        let (closed_tx, closed) = mpsc::channel();
        let server = serve(Answer::Upgrade, move |peer| {
            // Say nothing until the client says goodbye.
            let said = peer.close_from_client();
            let _ = closed_tx.send(said);
            // The answer a server owes.
            peer.close();
        });
        let mut socket = open(&server);
        assert_eq!(
            socket
                .receive(Duration::from_millis(100))
                .expect("nothing yet"),
            None
        );
        let started = Instant::now();
        socket.close();
        assert!(
            started.elapsed() < CLOSE_WAIT,
            "closing took {:?}",
            started.elapsed()
        );
        assert!(closed
            .recv_timeout(Duration::from_secs(20))
            .expect("a close frame"));
        // Nothing can be sent or received any more.
        assert!(matches!(
            socket.receive(Duration::from_millis(10)),
            Err(SocketError::Closed(_))
        ));
        assert!(socket.send(Message::Text("x".to_string())).is_err());
    }

    #[test]
    fn a_server_that_does_not_answer_the_close_is_given_up_on() {
        let server = serve(Answer::Upgrade, |peer| {
            // Read the close frame, and never answer it.
            let _ = peer.close_from_client();
            // Stay silent for longer than the client waits, then hang up.
            thread::sleep(CLOSE_WAIT + Duration::from_secs(2));
            peer.hang_up();
        });
        let mut socket = open(&server);
        assert_eq!(
            socket
                .receive(Duration::from_millis(50))
                .expect("nothing yet"),
            None
        );
        let started = Instant::now();
        socket.close();
        let took = started.elapsed();
        // It waited for the answer, and did not wait for the server.
        assert!(took >= CLOSE_WAIT - Duration::from_millis(500), "{took:?}");
        assert!(took < CLOSE_WAIT + Duration::from_secs(2), "{took:?}");
        drop(socket);
        // The reader that was left behind ends when the server hangs up,
        // and closes what it was holding.
        server
            .done
            .recv_timeout(Duration::from_secs(20))
            .expect("the server finished");
    }

    #[test]
    fn a_server_that_refuses_the_upgrade_is_an_error() {
        let server = serve(Answer::Status(403), |_| {});
        let error = WinHttpConnector::new()
            .open(&url(&server), "abc123")
            .err()
            .expect("an error");
        assert!(error.contains("403"), "{error}");
    }

    #[test]
    fn a_server_that_never_answers_the_upgrade_is_given_up_on() {
        let server = serve(Answer::Silence, |_| {});
        let mut connector = WinHttpConnector::with_handshake(Handshake {
            resolve: Duration::from_secs(1),
            connect: Duration::from_secs(1),
            send: Duration::from_secs(1),
            receive: Duration::from_millis(300),
        });
        let started = Instant::now();
        let error = connector
            .open(&url(&server), "abc123")
            .err()
            .expect("an error");
        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(!error.is_empty());
    }

    #[test]
    fn nothing_listening_is_an_error() {
        let port = {
            let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
            listener.local_addr().expect("the port").port()
        };
        let error = WinHttpConnector::new()
            .open(&format!("ws://127.0.0.1:{port}/listen"), "abc123")
            .err()
            .expect("an error");
        assert!(!error.is_empty());
    }

    #[test]
    fn sending_never_waits_for_the_network() {
        // A server that reads nothing: the frames pile up, the writer
        // waits, and the caller is told at once.
        let (hung_tx, hung) = mpsc::channel();
        let server = serve(Answer::Upgrade, move |peer| {
            thread::sleep(Duration::from_millis(500));
            peer.hang_up();
            let _ = hung_tx.send(());
        });
        let mut socket = open(&server);
        let frame = vec![0u8; 32 * 1024];
        let started = Instant::now();
        let mut sent = 0usize;
        let outcome = loop {
            match socket.send(Message::Binary(frame.clone())) {
                Ok(()) => {
                    sent += 1;
                    assert!(sent <= 10_000, "the queue never filled");
                }
                Err(error) => break error,
            }
        };
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "sending took {:?}",
            started.elapsed()
        );
        match outcome {
            SocketError::Failed(reason) => assert!(reason.contains("keeping up"), "{reason}"),
            other => panic!("expected the queue to fill, got {other:?}"),
        }
        // Closing does not wait for the writer either.
        let started = Instant::now();
        socket.close();
        assert!(
            started.elapsed() < CLOSE_WAIT + Duration::from_secs(2),
            "closing took {:?}",
            started.elapsed()
        );
        drop(socket);
        hung.recv_timeout(Duration::from_secs(20))
            .expect("the server hung up");
    }

    #[test]
    fn the_speech_session_runs_on_this_socket() {
        use cloakiq_audio::{Options, Shared, Speech, StreamConfig};

        // The session builds its own address; this sends it to the test
        // server instead.
        struct At {
            inner: WinHttpConnector,
            url: String,
        }
        impl Connector for At {
            fn connect(
                &mut self,
                _url: &str,
                api_key: &str,
            ) -> Result<Box<dyn Socket + Send>, String> {
                Ok(Box::new(self.inner.open(&self.url, api_key)?))
            }
        }

        let server = serve(Answer::Upgrade, |peer| {
            // One frame of audio, then the words, as the engine sends them.
            let frame = peer.message().expect("a frame");
            assert_eq!(frame.0, 2);
            assert_eq!(frame.1.len(), 320);
            peer.text(
                "{\"type\":\"Results\",\"channel\":{\"alternatives\":[{\"transcript\":\"what is a binary tree\"}]},\"is_final\":true,\"speech_final\":true}",
            );
            peer.close_from_client();
        });
        let connector = At {
            inner: WinHttpConnector::new(),
            url: url(&server),
        };
        let speech = Speech::start(
            Box::new(connector),
            StreamConfig::default(),
            "abc123",
            Options::default(),
        )
        .expect("a session");
        let shared: Arc<Mutex<Shared>> = speech.shared();
        speech.audio().send(vec![1; 160]).expect("a frame");

        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if shared.lock().expect("the state").transcript.final_text() == "what is a binary tree"
            {
                break;
            }
            assert!(Instant::now() < deadline, "the words never came");
            thread::sleep(Duration::from_millis(20));
        }
        speech.stop();
        speech.join();
        server
            .done
            .recv_timeout(Duration::from_secs(20))
            .expect("the server finished");
    }
}
