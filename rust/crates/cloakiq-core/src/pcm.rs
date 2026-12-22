//! Turns captured audio into the frames the speech engine expects.
//!
//! The Electron app does this in an AudioWorklet (`RawChunker` in
//! `src/hooks/useInterviewAudio.ts`): every block is mixed down to mono, each
//! sample is clamped to -1..1 and scaled to a 16-bit integer, and a frame is
//! sent once 160 samples (10 ms at 16 kHz) have accumulated. This module is
//! the same rule in Rust, so both paths put the same bytes on the wire.
//!
//! It also holds the two steps that come before the worklet in the Electron
//! app: [`Level`] (the 2.6 gain and the compressor of the audio graph) and
//! [`Resampler`], which takes the place of the browser resampling the capture
//! to 16 kHz.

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

/// The gain and the compressor of the Electron app's audio graph
/// (`voiceBoost` and `compressor` in `useInterviewAudio.ts`), in that order.
///
/// The compressor has the same settings as the Web Audio node — threshold
/// -42 dB, knee 28 dB, ratio 8, attack 3 ms, release 180 ms, and the make-up
/// gain Web Audio applies by itself — but it is a simpler circuit: no
/// look-ahead, and a peak envelope where the node has an adaptive one. It
/// gives the same shape (quiet speech lifted, loud speech held back), not
/// the same samples.
pub struct Level {
    attack: f64,
    release: f64,
    makeup: f64,
    envelope: f64,
}

impl Level {
    /// The gain the app applies before the compressor.
    pub const GAIN: f32 = 2.6;
    /// The level above which the compressor starts to act, in decibels.
    pub const THRESHOLD_DB: f64 = -42.0;
    /// How wide the soft transition into the ratio is, in decibels.
    pub const KNEE_DB: f64 = 28.0;
    /// How much of every 8 dB above the knee is let through.
    pub const RATIO: f64 = 8.0;
    /// How quickly the compressor starts to act, in seconds.
    pub const ATTACK_S: f64 = 0.003;
    /// How quickly it lets go, in seconds.
    pub const RELEASE_S: f64 = 0.18;

    pub fn new(sample_rate: u32) -> Level {
        let sample_rate = sample_rate.max(1) as f64;
        Level {
            attack: 1.0 - (-1.0 / (Self::ATTACK_S * sample_rate)).exp(),
            release: 1.0 - (-1.0 / (Self::RELEASE_S * sample_rate)).exp(),
            // Web Audio's make-up gain: the compressor's own loss at full
            // scale, given back to the power 0.6.
            makeup: 10f64.powf(-0.6 * curve(0.0) / 20.0),
            envelope: 0.0,
        }
    }

    /// Applies the gain and the compressor to a block, in place.
    pub fn process(&mut self, samples: &mut [f32]) {
        for sample in samples.iter_mut() {
            let boosted = *sample as f64 * Self::GAIN as f64;
            let level = boosted.abs();
            let rate = if level > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope += (level - self.envelope) * rate;
            // Below the threshold the curve is the identity, so the gain is
            // one and nothing is done to the sample.
            let gain = if self.envelope >= THRESHOLD_LINEAR {
                10f64.powf((curve(to_db(self.envelope)) - to_db(self.envelope)) / 20.0)
            } else {
                1.0
            };
            *sample = (boosted * gain * self.makeup) as f32;
        }
    }
}

/// 10^(THRESHOLD_DB / 20): the threshold as a sample value.
const THRESHOLD_LINEAR: f64 = 0.007_943_282_347_242_814;

fn to_db(linear: f64) -> f64 {
    20.0 * linear.log10()
}

/// The compressor's static curve: the output level for an input level, both
/// in decibels. It is the identity below the threshold, a quadratic knee
/// above it, and a straight line of the ratio's slope after the knee; the
/// knee meets the line in value and in slope.
fn curve(db: f64) -> f64 {
    let threshold = Level::THRESHOLD_DB;
    let knee = Level::KNEE_DB;
    let slope = 1.0 / Level::RATIO;
    if db <= threshold {
        db
    } else if db < threshold + knee {
        let over = db - threshold;
        threshold + over + (slope - 1.0) * over * over / (2.0 * knee)
    } else {
        threshold + knee * (1.0 + slope) / 2.0 + (db - threshold - knee) * slope
    }
}

/// Changes the rate of mono audio. Each output sample is the average of the
/// input over the window one output sample covers, so nothing above the new
/// rate's Nyquist frequency is folded back into the speech band.
pub struct Resampler {
    /// Input samples per output sample.
    ratio: f64,
    /// Input samples not yet used.
    buffer: Vec<f32>,
    /// Where the next output window starts in `buffer`.
    position: f64,
}

impl Resampler {
    /// A resampler from one rate to another. Equal rates copy the samples.
    pub fn new(from_rate: u32, to_rate: u32) -> Resampler {
        Resampler {
            ratio: from_rate.max(1) as f64 / to_rate.max(1) as f64,
            buffer: Vec::new(),
            position: 0.0,
        }
    }

    /// Adds a block of input and returns the output samples it completes.
    /// What does not fill a whole window waits for the next block.
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        self.buffer.extend_from_slice(samples);
        let mut out = Vec::new();
        loop {
            let start = self.position;
            let end = start + self.ratio;
            if end > self.buffer.len() as f64 {
                break;
            }
            let first = start.floor() as usize;
            let last = (end.ceil() as usize).min(self.buffer.len());
            let mut sum = 0.0;
            for (offset, sample) in self.buffer[first..last].iter().enumerate() {
                let low = (first + offset) as f64;
                let overlap = (low + 1.0).min(end) - low.max(start);
                if overlap > 0.0 {
                    sum += *sample as f64 * overlap;
                }
            }
            out.push((sum / self.ratio) as f32);
            self.position = end;
        }
        let used = self.position.floor() as usize;
        if used > 0 {
            self.buffer.drain(..used);
            self.position -= used as f64;
        }
        out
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

    #[test]
    fn a_resampler_that_does_not_change_the_rate_copies() {
        let mut resampler = Resampler::new(16_000, 16_000);
        assert_eq!(resampler.push(&[0.1, 0.2, 0.3]), vec![0.1, 0.2, 0.3]);
        assert_eq!(resampler.push(&[]), Vec::<f32>::new());
        assert_eq!(resampler.push(&[0.4]), vec![0.4]);
    }

    #[test]
    fn a_third_of_the_rate_averages_three_samples() {
        let mut resampler = Resampler::new(48_000, 16_000);
        let input: Vec<f32> = (0..12).map(|i| i as f32).collect();
        let output = resampler.push(&input);
        // (0+1+2)/3, (3+4+5)/3, (6+7+8)/3, (9+10+11)/3
        assert_eq!(output, vec![1.0, 4.0, 7.0, 10.0]);
        // Nothing is left over and nothing is invented.
        assert_eq!(resampler.push(&[]), Vec::<f32>::new());
    }

    #[test]
    fn a_block_that_does_not_fill_a_window_waits_for_the_next() {
        let mut resampler = Resampler::new(48_000, 16_000);
        assert_eq!(resampler.push(&[1.0, 2.0]), Vec::<f32>::new());
        assert_eq!(resampler.push(&[3.0, 4.0, 5.0, 6.0]), vec![2.0, 5.0]);
        // Half a window is left; the next block completes it.
        assert_eq!(resampler.push(&[7.0, 8.0]), Vec::<f32>::new());
        assert_eq!(resampler.push(&[9.0, 10.0]), vec![8.0]);
    }

    #[test]
    fn a_rate_that_is_not_a_multiple_weights_the_samples_it_overlaps() {
        // 44.1 kHz to 16 kHz: every output sample covers 2.75625 inputs.
        let mut resampler = Resampler::new(44_100, 16_000);
        let output = resampler.push(&vec![1.0f32; 442]);
        assert_eq!(output.len(), 160);
        assert!(output.iter().all(|sample| (*sample - 1.0).abs() < 1e-5));
    }

    #[test]
    fn a_resampler_cuts_off_what_the_new_rate_cannot_carry() {
        // A 6 kHz tone at 48 kHz, three samples per cycle. Averaging three
        // samples cancels it; without the average it would come back as a
        // 2 kHz tone at 16 kHz.
        let input: Vec<f32> = (0..480)
            .map(|i| if i % 3 == 0 { 1.0 } else { -0.5 })
            .collect();
        let mut resampler = Resampler::new(48_000, 16_000);
        let output = resampler.push(&input);
        assert_eq!(output.len(), 160);
        assert!(output.iter().all(|sample| sample.abs() < 1e-6));
    }

    #[test]
    fn the_level_lifts_quiet_audio_by_the_gain() {
        // Far below the threshold the compressor does nothing, so the
        // output is the gain times the make-up gain.
        let mut level = Level::new(16_000);
        let mut samples = vec![0.001f32; 1_600];
        level.process(&mut samples);
        let expected = 0.001 * Level::GAIN * level.makeup as f32;
        assert!(
            (samples[1_599] - expected).abs() < 1e-6,
            "{}",
            samples[1_599]
        );
        assert!(expected > 0.004, "{expected}");
    }

    #[test]
    fn the_level_holds_loud_audio_back() {
        let mut level = Level::new(16_000);
        let mut samples = vec![0.5f32; 1_600];
        level.process(&mut samples);
        let last = samples[1_599];
        // The gain and the make-up together would give 0.5 * 2.6 * 5.4, far
        // above full scale; the compressor keeps it under.
        assert!(last.abs() < 1.0, "{last}");
        assert!(last.abs() > 0.2, "{last}");
    }

    #[test]
    fn the_level_follows_a_peak_and_lets_go_of_it() {
        let mut level = Level::new(16_000);
        let mut loud = vec![0.5f32; 800];
        level.process(&mut loud);
        assert!(loud.last().expect("a sample").abs() < 1.0);
        // A second of a small signal: the envelope has decayed (the release
        // is 180 ms) below the threshold, so the gain is back to one.
        let mut quiet = vec![0.001f32; 16_000];
        level.process(&mut quiet);
        let released = *quiet.last().expect("a sample");
        let uncompressed = 0.001 * Level::GAIN * level.makeup as f32;
        assert!((released - uncompressed).abs() < 1e-6, "{released}");
    }

    #[test]
    fn the_curve_is_continuous_at_both_ends_of_the_knee() {
        let threshold = Level::THRESHOLD_DB;
        let knee_end = threshold + Level::KNEE_DB;
        assert!((curve(threshold) - threshold).abs() < 1e-9);
        assert!((curve(threshold - 10.0) - (threshold - 10.0)).abs() < 1e-9);
        let before = curve(knee_end - 1e-6);
        let after = curve(knee_end + 1e-6);
        assert!((before - after).abs() < 1e-5, "{before} against {after}");
        // Above the knee the slope is the ratio's.
        let slope = (curve(knee_end + 8.0) - curve(knee_end)) / 8.0;
        assert!((slope - 1.0 / Level::RATIO).abs() < 1e-9);
    }
}
