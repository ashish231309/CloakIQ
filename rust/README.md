# CloakIQ in Rust

The beginnings of the Rust build of CloakIQ. This is milestone 0: the
workspace, its crates and the CI that builds them. Nothing here ships yet. The
app users install is still the Electron one in the repository root.

## Layout

| Crate | What it is | State |
| --- | --- | --- |
| `cloakiq-core` | Audio framing, the timing of a live turn, the question detector's contract | Framing and turn timing are written and tested. The detector is not ported. |
| `cloakiq-audio` | The speech stream: its parameters and URL | Configuration only. Capture and the socket come with the native audio path. |
| `cloakiq-win` | The Windows calls: capture exclusion and its read-back | The policy is written and tested against a fake. The real `user32.dll` calls are compiled on Windows only. |
| `cloakiq-cli` | The headless build (`cloakiq`) | `info`, `version` and `help`. |
| `cloakiq-app` | The interface | A placeholder until the toolkit is chosen. |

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

## What is not here yet

- **The question detector.** It is still `src/lib/questionDetector.ts`.
  Porting it, with a fixture that compares both on the same sentences, is the
  next milestone.
- **Audio capture and the Deepgram socket**, the provider clients, the prompts,
  the settings store and the interface.
- **An installer.** The `rust-installer` CI job uploads a portable zip of the
  command-line build as `cloakiq-windows-installer-rust`. A real installer
  comes with the interface.

## Decisions

- **Each app stands alone.** The Rust app has every feature and its own
  DPAPI-protected store. Nothing in it needs the Electron app to be installed.
- **Settings come across once.** On its first run the Rust app offers to import
  the Electron app's store if it is there, and Settings has an *Import from the
  Electron app* action for later changes. The two apps never write the same
  file, so neither can damage the other's data.

## Open

- The interface toolkit: iced or Slint (see
  `docs/evaluation-rust-desktop.md`).
