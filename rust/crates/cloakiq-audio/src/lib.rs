//! The speech stream: how captured audio is framed, where it is sent, and
//! what comes back.
//!
//! `StreamConfig` is the stream's configuration and its URL - the parameters
//! `src/hooks/useInterviewAudio.ts` opens the Deepgram socket with.
//! `transcript` reads the engine's messages, and `session` is the
//! conversation itself, written against the `socket` traits so it is tested
//! with no network. `pump` is the audio graph between a capture and a
//! session. Capturing the audio and the WebSocket are in `cloakiq-win`.

pub mod pump;
pub mod session;
pub mod socket;
pub mod transcript;

pub use session::{Options, Shared, Speech};

use cloakiq_core::pcm;

/// How the stream to the speech engine is set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamConfig {
    /// The rate of the samples that are sent.
    pub sample_rate: u32,
    /// The language, when the user set one. The engine's own default
    /// (English) applies when it is None.
    pub language: Option<String>,
}

impl Default for StreamConfig {
    fn default() -> Self {
        StreamConfig {
            sample_rate: pcm::SAMPLE_RATE,
            language: None,
        }
    }
}

impl StreamConfig {
    /// The samples in one frame: ten milliseconds at this rate.
    pub fn frame_samples(&self) -> usize {
        (self.sample_rate as usize * pcm::FRAME_MS as usize) / 1000
    }

    /// A chunker that batches captured audio into frames of that size.
    pub fn chunker(&self) -> pcm::Chunker {
        pcm::Chunker::new(self.frame_samples())
    }

    /// The WebSocket URL, with the parameters the app has always used.
    pub fn listen_url(&self) -> String {
        let mut url = String::from("wss://api.deepgram.com/v1/listen?model=nova-2");
        url.push_str("&smart_format=true&encoding=linear16");
        url.push_str("&sample_rate=");
        url.push_str(&self.sample_rate.to_string());
        url.push_str("&channels=1&interim_results=true");
        // The engine advises at least 1000 ms here; 1100 ms is the earliest
        // value that does not cut off a speaker who pauses mid-question.
        url.push_str("&utterance_end_ms=1100&endpointing=300");
        url.push_str("&vad_events=true&no_delay=true");
        if let Some(language) = &self.language {
            url.push_str("&language=");
            url.push_str(language);
        }
        url
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_url_carries_the_stream_parameters() {
        let url = StreamConfig::default().listen_url();
        assert!(url.starts_with("wss://api.deepgram.com/v1/listen?"));
        for parameter in [
            "model=nova-2",
            "smart_format=true",
            "encoding=linear16",
            "sample_rate=16000",
            "channels=1",
            "interim_results=true",
            "utterance_end_ms=1100",
            "endpointing=300",
            "vad_events=true",
            "no_delay=true",
        ] {
            assert!(url.contains(parameter), "missing {parameter}");
        }
        assert!(!url.contains("language="));
    }

    #[test]
    fn a_language_is_added_only_when_it_was_set() {
        let config = StreamConfig {
            language: Some("hi".to_string()),
            ..StreamConfig::default()
        };
        assert!(config.listen_url().ends_with("&language=hi"));
    }

    #[test]
    fn a_frame_is_ten_milliseconds() {
        assert_eq!(StreamConfig::default().frame_samples(), 160);
        let config = StreamConfig {
            sample_rate: 48_000,
            language: None,
        };
        assert_eq!(config.frame_samples(), 480);
    }
}
