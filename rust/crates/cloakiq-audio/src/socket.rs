//! What the speech stream needs of a WebSocket.
//!
//! The session in `session.rs` is written against this trait, so the whole
//! conversation with the speech engine — what is sent, what each message
//! changes, when a keepalive goes out, what a dropped connection does — is
//! tested without a network. `cloakiq-win` has the socket that speaks it.

use std::time::Duration;

/// One message on the socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// A JSON message, as text.
    Text(String),
    /// A frame of audio, as the engine expects it.
    Binary(Vec<u8>),
}

/// Why a socket call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketError {
    /// The connection is gone. Nothing more can be sent or received.
    Closed(String),
    /// The call failed. The connection may still be there.
    Failed(String),
}

/// An open WebSocket.
pub trait Socket {
    /// Sends one message.
    fn send(&mut self, message: Message) -> Result<(), SocketError>;
    /// Waits up to `timeout` for a message. `Ok(None)` means none came in
    /// time; `Err(SocketError::Closed)` means the other side has gone.
    fn receive(&mut self, timeout: Duration) -> Result<Option<Message>, SocketError>;
    /// Closes the socket.
    fn close(&mut self);
}

/// Opens the sockets the session talks through.
pub trait Connector {
    /// Opens a socket to `url`, authenticated with `api_key`. The error is
    /// shown to the user as it is.
    fn connect(&mut self, url: &str, api_key: &str) -> Result<Box<dyn Socket + Send>, String>;
}
