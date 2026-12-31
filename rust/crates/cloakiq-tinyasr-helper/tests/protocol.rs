//! The sidecar's end of the pipe: bad arguments and an unloadable
//! model are answered on stdout (or stderr) with a non-zero exit, so
//! the Electron main process can say what happened instead of hanging
//! on a dead process. A real model's streaming is the recognizer's
//! own tested behaviour, reached through the shared translator.

use std::process::{Command, Stdio};

const HELPER: &str = env!("CARGO_BIN_EXE_cloakiq-tinyasr-helper");

#[test]
fn missing_arguments_are_a_usage_error() {
    let out = Command::new(HELPER)
        .stdin(Stdio::null())
        .output()
        .expect("the helper runs");
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("usage:"), "{stderr}");
}

#[test]
fn an_unloadable_model_is_an_error_line() {
    let dir = std::env::temp_dir().join(format!("cloakiq-tinyasr-helper-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the scratch directory");
    let asr = dir.join("pack.tzf");
    let vad = dir.join("silero_vad.onnx");
    std::fs::write(&asr, b"not a model").expect("the recognizer file");
    std::fs::write(&vad, b"not vad either").expect("the vad file");
    let out = Command::new(HELPER)
        .args([
            "--asr",
            asr.to_str().expect("a path"),
            "--vad",
            vad.to_str().expect("a path"),
            "--lang",
            "en",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("the helper runs");
    assert_ne!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"type\":\"error\""), "{stdout}");
    assert!(
        stdout.contains("TinyASR could not load its model"),
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
