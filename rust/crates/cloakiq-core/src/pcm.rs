//! Turns captured audio into the frames the speech engine expects.
//!
//! The Electron app does this in an AudioWorklet (`RawChunker` in
//! `src/hooks/useInterviewAudio.ts`): every block is mixed down to mono, each
//! sample is clamped to -1..1 and scaled to a 16-bit integer, and a frame is
//! sent once 160 samples (10 ms at 16 kHz) have accumulated. This module is
//! the same rule in Rust, so both paths put the same bytes on the wire.

/// The rate the speech model expects.
pub const SAMPLE_RATE: u32 = 16_000;

/// How long one frame is.
pub const FRAME_MS: u32 = 10;

/// The samples in one frame at `SAMPLE_RATE`.
pub const FRAME_SAMPLES: usize = 160;

/// One sample in linear16, the encoding the engine is told to expect.
pub fn sample_to_i16(sample: f32) -> i16 {
    let clamped = sample.clamp(-1.0, 1.0);
    if clamped < 0.0 {
        (clamped * 32_768.0) as i16
    } else {
        (clamped * 32_767.0) as i16
    }
}

/// A frame as the little-endian bytes the WebSocket carries.
pub fn frame_to_bytes(frame: &[i16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(frame.len() * 2);
    for sample in frame {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

/// Mixes blocks down to mono and batches them into frames.
pub struct Chunker {
    target_samples: usize,
    batch: Vec<i16>,
}

impl Chunker {
    /// A chunker that sends a frame once `target_samples` have accumulated.
    /// Zero means the default frame size.
    pub fn new(target_samples: usize) -> Self {
        let target_samples = if target_samples == 0 {
            FRAME_SAMPLES
        } else {
            target_samples
        };
        Chunker {
            target_samples,
            batch: Vec::with_capacity(target_samples),
        }
    }

    /// Adds one block of audio, one slice per channel, and returns a frame
    /// once enough samples have accumulated. A channel that is shorter than
    /// the first one counts as silence for the samples it lacks.
    pub fn push(&mut self, channels: &[&[f32]]) -> Option<Vec<i16>> {
        let first = channels.first()?;
        let count = channels.len() as f32;
        for (i, sample) in first.iter().enumerate() {
            let mut sum = *sample;
            for channel in &channels[1..] {
                sum += channel.get(i).copied().unwrap_or(0.0);
            }
            self.batch.push(sample_to_i16(sum / count));
        }
        if self.batch.len() >= self.target_samples {
            let empty = Vec::with_capacity(self.target_samples);
            return Some(std::mem::replace(&mut self.batch, empty));
        }
        None
    }

    /// The samples waiting for the next frame.
    pub fn pending(&self) -> usize {
        self.batch.len()
    }

    /// What is left when the stream ends: a block too short for a frame.
    pub fn flush(&mut self) -> Option<Vec<i16>> {
        if self.batch.is_empty() {
            return None;
        }
        let empty = Vec::with_capacity(self.target_samples);
        Some(std::mem::replace(&mut self.batch, empty))
    }
}

impl Default for Chunker {
    /// The frame size the speech model expects: 10 ms at 16 kHz.
    fn default() -> Self {
        Chunker::new(FRAME_SAMPLES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_size_is_ten_milliseconds() {
        let expected = (SAMPLE_RATE as usize) * (FRAME_MS as usize) / 1000;
        assert_eq!(FRAME_SAMPLES, expected);
    }

    #[test]
    fn samples_are_clamped_and_scaled() {
        assert_eq!(sample_to_i16(0.0), 0);
        assert_eq!(sample_to_i16(1.0), 32_767);
        assert_eq!(sample_to_i16(-1.0), -32_768);
        assert_eq!(sample_to_i16(1.5), 32_767);
        assert_eq!(sample_to_i16(-1.5), -32_768);
        assert_eq!(sample_to_i16(f32::NAN), 0);
    }

    #[test]
    fn channels_are_mixed_to_mono() {
        let mut chunker = Chunker::new(2);
        let left = [1.0f32, 0.0];
        let right = [0.0f32, 1.0];
        let frame = chunker.push(&[&left, &right]).expect("a frame");
        assert_eq!(frame, vec![16_383, 16_383]);
    }

    #[test]
    fn a_frame_is_sent_once_the_target_is_reached() {
        let mut chunker = Chunker::new(4);
        assert_eq!(chunker.push(&[&[0.0, 0.0, 0.0]]), None);
        assert_eq!(chunker.pending(), 3);
        // The whole batch goes out, as the AudioWorklet does: three samples
        // from the first block and two from the second.
        let frame = chunker.push(&[&[0.0, 0.0]]).expect("a frame");
        assert_eq!(frame.len(), 5);
        assert_eq!(chunker.pending(), 0);
        assert_eq!(chunker.flush(), None);
    }

    #[test]
    fn a_short_channel_counts_as_silence() {
        let mut chunker = Chunker::new(2);
        let full = [1.0f32, 1.0];
        let short = [1.0f32];
        let frame = chunker.push(&[&full, &short]).expect("a frame");
        // (1 + 1) / 2 and (1 + 0) / 2
        assert_eq!(frame, vec![32_767, 16_383]);
    }

    #[test]
    fn what_is_left_can_be_flushed() {
        let mut chunker = Chunker::default();
        assert_eq!(chunker.push(&[&[0.5, 0.5]]), None);
        let rest = chunker.flush().expect("what is left");
        assert_eq!(rest, vec![16_383, 16_383]);
        assert_eq!(chunker.flush(), None);
    }

    #[test]
    fn no_channels_is_no_frame() {
        let mut chunker = Chunker::default();
        let empty: [&[f32]; 0] = [];
        assert_eq!(chunker.push(&empty), None);
    }

    #[test]
    fn frames_are_little_endian() {
        assert_eq!(frame_to_bytes(&[1, -1]), vec![1, 0, 255, 255]);
    }
}
