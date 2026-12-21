//! The headless build of CloakIQ: what the core can do without an interface.

use cloakiq_audio::StreamConfig;
use cloakiq_core::detector::{detect_question, Context};
use cloakiq_core::VERSION;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("info") => print_info(),
        Some("version") | Some("--version") | Some("-V") => println!("cloakiq {VERSION}"),
        Some("help") | Some("--help") | Some("-h") => print_help(),
        Some("detect") => detect(&args[1..]),
        Some(other) => {
            eprintln!("Unknown command: {other}");
            print_help();
            std::process::exit(2);
        }
    }
}

fn print_info() {
    let config = StreamConfig::default();
    println!("CloakIQ {VERSION} (Rust)");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("speech stream: {}", config.listen_url());
    println!("frame: {} samples", config.frame_samples());
    println!("question detector: ported from the Electron app, checked against it");
}

fn detect(args: &[String]) {
    let (flags, words): (Vec<&String>, Vec<&String>) =
        args.iter().partition(|a| a.starts_with("--"));
    if words.is_empty() {
        eprintln!("usage: cloakiq detect [--after-answer] [--early] [--confidence <0..1>] <text>");
        std::process::exit(2);
    }
    let mut context = Context::default();
    let mut skip = false;
    for (i, flag) in flags.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        match flag.as_str() {
            "--after-answer" => context.after_answer = true,
            "--early" => context.early_in_call = true,
            "--confidence" => {
                let Some(value) = flags.get(i + 1).and_then(|v| v.parse::<f32>().ok()) else {
                    eprintln!("--confidence needs a number between 0 and 1");
                    std::process::exit(2);
                };
                context.confidence = Some(value);
                skip = true;
            }
            other => {
                eprintln!("Unknown option: {other}");
                std::process::exit(2);
            }
        }
    }
    let text = words
        .iter()
        .map(|w| w.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let verdict = detect_question(&text, &context);
    println!(
        "{} {} {} {}",
        if verdict.is_question {
            "question"
        } else {
            "not-a-question"
        },
        verdict.confidence,
        verdict.reason.as_str(),
        if verdict.complete {
            "complete"
        } else {
            "unfinished"
        }
    );
}

fn print_help() {
    println!("cloakiq - the headless build of CloakIQ");
    println!();
    println!("  cloakiq              what this build is");
    println!("  cloakiq version      the version");
    println!("  cloakiq detect TEXT  what the question detector decides about TEXT");
    println!("  cloakiq help         this text");
}
