//! The headless build of CloakIQ: what the core can do without an interface.

use cloakiq_audio::StreamConfig;
use cloakiq_core::VERSION;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("info") => print_info(),
        Some("version") | Some("--version") | Some("-V") => println!("cloakiq {VERSION}"),
        Some("help") | Some("--help") | Some("-h") => print_help(),
        Some(other) => {
            eprintln!("Unknown command: {other}");
            print_help();
            std::process::exit(2);
        }
    }
}

fn print_info() {
    let config = StreamConfig::default();
    println!("CloakIQ {VERSION} (Rust workspace, milestone 0)");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("speech stream: {}", config.listen_url());
    println!("frame: {} samples", config.frame_samples());
    println!("question detector: not ported yet (still the TypeScript one)");
}

fn print_help() {
    println!("cloakiq - the headless build of CloakIQ");
    println!();
    println!("  cloakiq            what this build is");
    println!("  cloakiq version    the version");
    println!("  cloakiq help       this text");
}
