# CloakIQ in Rust

The Rust build of CloakIQ, next to the Electron app in the repository root.
It is being built to stand alone: when it is finished, a user who installs
only this app has every feature, and so does a user who installs only the
Electron app.

## Layout

| Crate | What it is | State |
| --- | --- | --- |
| `cloakiq-core` | Audio framing, the timing of a live turn, the question detector, JSON | Written and tested. No external dependency. |
| `cloakiq-audio` | The speech stream: its parameters and URL | Configuration only. Capture and the socket come with the native audio path. |
| `cloakiq-win` | The Windows calls: capture exclusion and its read-back | The policy is written and tested against a fake. The real `user32.dll` calls are compiled on Windows only. |
| `cloakiq-cli` | The headless build (`cloakiq`) | `info`, `version`, `detect` and `help`. |
| `cloakiq-app` | The interface | A placeholder until the interface is written. |

No crate has an external dependency yet, so a build needs nothing beyond the
toolchain. `Cargo.lock` is committed all the same: the workspace ships
binaries, and the lock file keeps every build on the same dependency graph
(empty as it is today).

## Build and test

    cd rust
    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo fmt --all --check

The toolchain is the one in `rust-toolchain.toml` (stable, with `rustfmt` and
`clippy`); `rustup` installs it on first use.

## Version

The workspace version in `Cargo.toml` is the app's version, and every crate
inherits it. `node scripts/check-rust-version.mjs` fails when the two drift
apart or when a crate sets its own version. It runs in `npm run check` and in
the `rust-check` CI job, before cargo does.

## The question detector

`cloakiq-core::detector` is the port of `src/lib/questionDetector.ts`: the same
word lists (`detector_data.rs`), the same scores, the same reasons. The two
are kept honest by a fixture:

    node scripts/gen-detector-fixture.mjs          # write the fixture
    node scripts/gen-detector-fixture.mjs --check  # fail if it is out of date

The script runs the TypeScript detector over a few thousand sentences and
contexts and writes its verdicts to
`crates/cloakiq-core/tests/fixtures/detector-parity.jsonl`.
`cargo test` then checks that the Rust detector gives the same verdict for
every one of them. Run the script again after changing the TypeScript
detector, and again after changing the Rust one.

## Roadmap

| Milestone | What it delivers |
| --- | --- |
| 0 | The workspace, the crates and the CI that builds them. Done. |
| 1 | The question detector in Rust, checked against the TypeScript one. Done. |
| 2 | The engine without an interface: the settings store, the AI providers with their fallback and health rules, the prompts, audio capture and the Deepgram stream, screen capture, hotkeys and stealth. |
| 3 | The interface in Slint: the overlay, the settings panels, notes, export, attachments and About. |
| 4 | Parity: every feature of the Electron app has its Rust counterpart, both apps stand alone, and the Rust app imports the Electron store. |
| 5 | Packaging: the `.exe` artifacts of both apps and the release. |

## Decisions

- **Each app stands alone.** The Rust app has every feature and its own
  DPAPI-protected store. Nothing in it needs the Electron app to be installed.
- **Settings come across once.** On its first run the Rust app offers to import
  the Electron app's store if it is there, and Settings has an *Import from the
  Electron app* action for later changes. The two apps never write the same
  file, so neither can damage the other's data.
- **The interface is Slint** (version 1.19.1), with the AboutSlint notice in
  the About screen. Slint is free for desktop applications under its
  royalty-free licence when that notice is shown; the application's own files
  stay MIT. iced was the fallback and is not used. The reasons are in
  `docs/evaluation-rust-desktop.md` until that folder is removed.

## What is not here yet

- **Audio capture and the Deepgram socket**, the provider clients, the prompts,
  the settings store and the interface.
- **An installer.** The `rust-installer` CI job uploads a portable zip of the
  command-line build as `cloakiq-windows-installer-rust`. A real installer
  comes with the interface.
