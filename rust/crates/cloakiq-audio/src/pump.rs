//! From what a capture reads to the frames a session sends.
//!
//! The Electron app builds an audio graph in the browser: the capture goes
//! through a gain and a compressor, is resampled to 16 kHz, and a worklet
//! posts a frame every 160 samples. This module is that graph in Rust, as
//! one object and one loop, so it is tested without a sound card. The
//! capture itself - what the computer is playing - is in `cloakiq-win`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use cloakiq_core::pcm::{self, Chunker, Level, Resampler};

/// How long one read of the capture waits for sound. Short enough that a
/// stop is noticed at once, long enough that silence costs nothing.
pub const READ_WAIT: Duration = Duration::from_millis(100);

/// The audio graph: level, resample, frame.
pub struct Pump {
    level: Level,
    resampler: Resampler,
    chunker: Chunker,
}

impl Pump {
    /// A pump for a capture at `capture_rate`, sending frames at the rate
    /// the speech model expects.
    pub fn new(capture_rate: u32) -> Pump {
        Pump {
            level: Level::new(capture_rate),
            resampler: Resampler::new(capture_rate, pcm::SAMPLE_RATE),
            chunker: Chunker::new(pcm::FRAME_SAMPLES),
        }
    }

    /// The frames these samples complete, in order. A block too short for a
    /// frame waits for the next one, as in the worklet.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<i16>> {
        let mut loud = samples.to_vec();
        self.level.process(&mut loud);
        let resampled = self.resampler.push(&loud);
        let mut frames = Vec::new();
        let mut rest = resampled.as_slice();
        while !rest.is_empty() {
            // The chunker hands back one frame at a time, so it is fed no
            // more than what completes the next one.
            let missing = pcm::FRAME_SAMPLES - self.chunker.pending();
            let take = missing.min(rest.len());
            // One channel: the capture is already mono.
            if let Some(frame) = self.chunker.push(&[&rest[..take]]) {
                frames.push(frame);
            }
            rest = &rest[take..];
        }
        frames
    }
}

/// Reads `capture` until `stop` is set, and sends every frame to `audio`.
/// Ends when the capture fails, when the stop flag is set, or when the
/// session is gone; the first is returned as an error, the others are not.
pub fn run<C, E>(
    capture_rate: u32,
    mut capture: C,
    audio: &Sender<Vec<i16>>,
    stop: &AtomicBool,
) -> Result<(), E>
where
    C: FnMut(Duration) -> Result<Vec<f32>, E>,
{
    let mut pump = Pump::new(capture_rate);
    while !stop.load(Ordering::Relaxed) {
        let samples = capture(READ_WAIT)?;
        for frame in pump.push(&samples) {
            if audio.send(frame).is_err() {
                // The session has stopped; nothing is listening.
                return Ok(());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn silence(rate: u32, seconds: usize) -> Vec<f32> {
        vec![0.0; rate as usize * seconds]
    }

    /// A tone of the given amplitude, one second long.
    fn tone(rate: u32, amplitude: f32) -> Vec<f32> {
        (0..rate)
            .map(|at| (at as f32 * 0.01).sin() * amplitude)
            .collect()
    }

    fn peak(frames: &[Vec<i16>]) -> f32 {
        frames
            .iter()
            .flatten()
            .map(|sample| (*sample as f32).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn a_second_of_capture_becomes_a_hundred_frames() {
        let mut pump = Pump::new(48_000);
        let frames = pump.push(&silence(48_000, 1));
        assert_eq!(frames.len(), 100);
        assert!(frames.iter().all(|frame| frame.len() == pcm::FRAME_SAMPLES));
        // Silence stays silence, whatever the gain does to it.
        assert!(frames.iter().flatten().all(|sample| *sample == 0));
    }

    #[test]
    fn every_frame_a_read_completes_comes_out_at_once() {
        // Half a second in one read: its fifty frames are not held back
        // for the next read.
        let mut pump = Pump::new(48_000);
        assert_eq!(pump.push(&silence(48_000, 1)[..24_000]).len(), 50);
        // A capture at another rate gives the same frames per second.
        let mut pump = Pump::new(44_100);
        let frames = pump.push(&silence(44_100, 1));
        assert!((99..=100).contains(&frames.len()), "{}", frames.len());
        // A capture that is already at the model's rate is copied.
        let mut pump = Pump::new(16_000);
        assert_eq!(pump.push(&silence(16_000, 1)).len(), 100);
    }

    #[test]
    fn a_block_too_short_for_a_frame_waits_for_the_next_one() {
        let mut pump = Pump::new(48_000);
        // 480 samples are one frame; 479 are not.
        assert!(pump.push(&vec![0.0; 479]).is_empty());
        assert_eq!(pump.push(&vec![0.0; 481]).len(), 2);
    }

    #[test]
    fn quiet_sound_is_lifted_and_loud_sound_is_held_back() {
        // Once the compressor has settled, which takes a few milliseconds.
        let mut pump = Pump::new(48_000);
        let quiet = pump.push(&tone(48_000, 0.001));
        let settled = &quiet[quiet.len() - 10..];
        let before = 0.001 * 32_767.0;
        assert!(peak(settled) > before * 5.0, "{}", peak(settled));

        let mut pump = Pump::new(48_000);
        let loud = pump.push(&tone(48_000, 0.5));
        let settled = &loud[loud.len() - 10..];
        let before = 0.5 * 32_767.0;
        assert!(peak(settled) < before, "{}", peak(settled));
        // Held back, but still there.
        assert!(peak(settled) > before / 4.0, "{}", peak(settled));
    }

    #[test]
    fn the_loop_stops_when_it_is_told_to() {
        let stop = AtomicBool::new(false);
        let (audio, frames) = mpsc::channel();
        let mut reads = 0;
        let result: Result<(), ()> = run(
            48_000,
            |wait| {
                assert_eq!(wait, READ_WAIT);
                reads += 1;
                stop.store(true, Ordering::SeqCst);
                Ok(vec![0.0; 480])
            },
            &audio,
            &stop,
        );
        assert_eq!(result, Ok(()));
        assert_eq!(reads, 1);
        assert_eq!(frames.try_iter().count(), 1);
    }

    #[test]
    fn a_capture_that_fails_ends_the_loop_with_its_error() {
        let stop = AtomicBool::new(false);
        let (audio, _frames) = mpsc::channel();
        let result = run(48_000, |_| Err("the device went away"), &audio, &stop);
        assert_eq!(result, Err("the device went away"));
    }

    #[test]
    fn the_loop_ends_when_the_session_is_gone() {
        let stop = AtomicBool::new(false);
        let (audio, frames) = mpsc::channel();
        drop(frames);
        let mut reads = 0;
        let result: Result<(), ()> = run(
            48_000,
            |_| {
                reads += 1;
                Ok(vec![0.0; 480])
            },
            &audio,
            &stop,
        );
        assert_eq!(result, Ok(()));
        assert_eq!(reads, 1);
    }
}
