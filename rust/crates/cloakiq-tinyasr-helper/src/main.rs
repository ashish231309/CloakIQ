//! The TinyASR sidecar for the Electron app.
//!
//! The Rust app links the recognizer in-process; Electron cannot, so
//! this small process does the same work behind pipes:
//!
//! - started as `cloakiq-tinyasr-helper --asr <pack.tzf> --vad
//!   <silero_vad.onnx> --lang <code>`;
//! - stdin carries audio frames: a little-endian `u32` byte length
//!   then that many bytes of 16 kHz mono s16le samples. A zero length
//!   asks the recognizer to finish the open sentence (the Finalize
//!   message's equivalent) and start a fresh session;
//! - stdout carries one JSON object per line: a `ready` line (with the
//!   model's languages) once loaded, an `error` line and a non-zero
//!   exit when the model cannot be loaded, and otherwise the
//!   Deepgram-shaped result messages `cloakiq_core::tinyasr`
//!   translates the recognizer's events into — the very messages the
//!   renderer's Deepgram handler already understands, so nothing
//!   downstream of transcription differs between the engines.
//!
//! Ending stdin ends the process, after a final flush of the open
//! sentence. Diagnostics go to stderr, never stdout.

use std::io::{self, BufWriter, Read, Write};
use std::process::exit;

use cloakiq_core::json::{self, Value};
use cloakiq_core::tinyasr::Translator;

fn json_line(members: Vec<(&str, Value)>) -> String {
    json::object(members).to_json()
}

fn fail(message: &str) -> ! {
    let line = json_line(vec![
        ("type", Value::String("error".to_string())),
        ("message", Value::String(message.to_string())),
    ]);
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
    exit(3);
}

/// The lines for one batch of recognizer events, written and flushed:
/// the renderer acts on each batch as it arrives. False when stdout
/// is gone (the app closed the pipe), which ends the process.
fn emit(out: &mut impl Write, translator: &mut Translator, events: Vec<tinyasr::Event>) -> bool {
    for line in translator.events(&cloakiq_audio::session::tinyasr_events(events)) {
        if writeln!(out, "{line}").is_err() {
            return false;
        }
    }
    out.flush().is_ok()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut asr, mut vad, mut lang) = (None, None, "en".to_string());
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--asr" => {
                i += 1;
                asr = args.get(i).cloned();
            }
            "--vad" => {
                i += 1;
                vad = args.get(i).cloned();
            }
            "--lang" => {
                i += 1;
                if let Some(value) = args.get(i) {
                    lang = value.clone();
                }
            }
            _ => {}
        }
        i += 1;
    }
    let (Some(asr), Some(vad)) = (asr, vad) else {
        eprintln!("usage: cloakiq-tinyasr-helper --asr <pack.tzf> --vad <silero_vad.onnx> [--lang <code>]");
        exit(2);
    };
    let mut models = match tinyasr::Models::load_file(&asr, &vad) {
        Ok(models) => models,
        Err(reason) => fail(&format!("TinyASR could not load its model: {reason}")),
    };
    // The bigger steps of a pass split over the fast cores; the beam
    // search of a live session stays on this thread either way.
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(4);
    models.set_threads(threads);
    let langs: Vec<Value> = models
        .langs()
        .into_iter()
        .map(|code| Value::String(code.to_string()))
        .collect();
    let mut session = match tinyasr::Session::new(&models, &lang, tinyasr::Options::default()) {
        Ok(session) => session,
        Err(reason) => fail(&reason),
    };
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let ready = json_line(vec![
        ("type", Value::String("ready".to_string())),
        ("langs", json::array(langs)),
    ]);
    if writeln!(out, "{ready}").is_err() || out.flush().is_err() {
        return;
    }
    let mut translator = Translator::new();
    loop {
        let mut header = [0u8; 4];
        if input.read_exact(&mut header).is_err() {
            break;
        }
        let len = u32::from_le_bytes(header) as usize;
        if len == 0 {
            // Finalize: the last words of the open sentence, then a
            // fresh session for whatever comes next.
            if !emit(&mut out, &mut translator, session.finish()) {
                return;
            }
            match tinyasr::Session::new(&models, &lang, tinyasr::Options::default()) {
                Ok(next) => {
                    session = next;
                    translator.reset();
                }
                Err(reason) => fail(&reason),
            }
            continue;
        }
        let mut buf = vec![0u8; len];
        if input.read_exact(&mut buf).is_err() {
            break;
        }
        let samples: Vec<f32> = buf
            .chunks(2)
            .filter(|pair| pair.len() == 2)
            .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
            .collect();
        if !emit(&mut out, &mut translator, session.push(&samples)) {
            return;
        }
    }
    // The app went away: say the last words, then end.
    let _ = emit(&mut out, &mut translator, session.finish());
}
