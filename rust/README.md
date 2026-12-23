# CloakIQ in Rust

The Rust build of CloakIQ, next to the Electron app in the repository root.
It is being built to stand alone: when it is finished, a user who installs
only this app has every feature, and so does a user who installs only the
Electron app.

## Layout

| Crate | What it is | State |
| --- | --- | --- |
| `cloakiq-core` | Everything with no interface and no platform: the question detector, the prompts, the settings store and its import of the Electron store, the notes, the transcript export, the AI rules (the order providers are tried in, the stand-in model, the health memory, the measured speeds), the seven provider clients (what each is sent and how its answer is read), the fallback chain and the hedge, the model catalog, the shortcuts, the languages, JSON, audio framing, the timing of a live turn, the resume reader (what a model answers about a resume, and what is attached to a chat message) | Written and tested. No external dependency. |
| `cloakiq-audio` | The speech stream: its parameters and URL, the reading of the engine's messages, the session itself and the audio graph between a capture and the session | Written and tested against a scripted socket. No external dependency. |
| `cloakiq-win` | The Windows calls: capture exclusion and its read-back, the HTTP transport, the seal of the store, the capture of what the computer is playing, the WebSocket the speech stream runs on, the screenshot, the global hotkeys and the process listing the meeting detector reads | The capture policy is written and tested against a fake. HTTP (`http.rs`) and the WebSocket (`socket.rs`) are written on `winhttp.dll` and tested against local servers. The store's protector (`dpapi.rs`) is the Data Protection API behind a trait. The audio capture (`audio.rs`) is WASAPI loopback, the screenshot (`screen.rs`) is GDI, the hotkeys (`hotkeys.rs`) are `RegisterHotKey` on a thread of their own, and the listing (`tasklist.rs`) runs `tasklist` with no window. The Windows calls are compiled on Windows only; what each of them does with data is tested on any machine. |
| `cloakiq-flow` | The app without its window: what it knows, what the interface and the shortcuts ask for, how an answer is asked for and shown, how a call is listened to, how a meeting is noticed and what is written to disk | Written and tested end to end against a stand-in for the network, the sound card, the screen and the disk. No external dependency. |
| `cloakiq-cli` | The headless build (`cloakiq`) | `info`, `version`, `detect` and `help`. |
| `cloakiq-app` | The interface, in Slint: the window around `cloakiq-flow`, and the one implementation of its `Platform` trait | The window and its tray icon, with every screen of the Electron app: home, the interview, API and audio setup, the answer, the chat, the transcript, the history, Settings, the meeting prompt and About. `--selftest` applies capture exclusion to the real window and reads it back. It is built in CI and has not been run on a real screen in this workspace. |

`cloakiq-core`, `cloakiq-audio`, `cloakiq-win`, `cloakiq-flow` and
`cloakiq-cli` have no external dependency. `cloakiq-app` uses Slint 1.19.1,
and `raw-window-handle` to reach the window. `Cargo.lock` is committed all the
same: the workspace ships binaries, and the lock file keeps every build on
the same dependency graph. CI republishes it as a build annotation whenever
cargo changes it.

## Build and test

    cd rust
    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo fmt --all --check

The toolchain is the one in `rust-toolchain.toml` (stable, with `rustfmt` and
`clippy`); `rustup` installs it on first use. 1.88 is the oldest release
that builds the workspace.

## Version

The workspace version in `Cargo.toml` is the app's version, and every crate
inherits it. `node scripts/check-rust-version.mjs` fails when the two drift
apart or when a crate sets its own version. It runs in `npm run check` and in
the `rust-check` CI job, before cargo does.

## Checked against the TypeScript

Nine parts of the core are ports of TypeScript that must not drift: the
question detector, the prompts (with the notes and the transcript export),
the reading of the Electron app's store, the rules that choose which AI
provider answers, the provider clients with the chain that moves from
one to the next, the meeting detector, the tests of an API key, the way
JavaScript reads Unicode, and the resume reader with the chat attachments.
Each has a fixture that a script writes from the TypeScript, and a test
that checks the Rust gives the same answer for every record in it.

| Fixture (in `crates/cloakiq-core/tests/fixtures/`) | Written by | Checked by |
| --- | --- | --- |
| `detector-parity.jsonl` | `node scripts/gen-detector-fixture.mjs` | `tests/detector_parity.rs` |
| `prompts-parity.jsonl` | `node scripts/gen-prompts-fixture.mjs` | `tests/prompts_parity.rs` |
| `electron-store.jsonl` | `node scripts/gen-store-fixture.mjs` | `tests/store_parity.rs` |
| `ai-parity.jsonl` | `node scripts/gen-ai-fixture.mjs` | `tests/ai_parity.rs` |
| `ai-stream-parity.jsonl` | `node scripts/gen-ai-stream-fixture.mjs` | `tests/ai_stream_parity.rs` |
| `meetings-parity.jsonl` | `node scripts/gen-meetings-fixture.mjs` | `tests/meetings_parity.rs` |
| `keys-parity.jsonl` | `node scripts/gen-keys-fixture.mjs` | `tests/keys_parity.rs` |
| `unicode.jsonl` | `node scripts/gen-unicode-fixture.mjs` | `tests/unicode_parity.rs` |
| `resume-parity.jsonl` | `node scripts/gen-resume-fixture.mjs` | `tests/resume_parity.rs` |

Each script takes `--check`, which fails when the fixture on disk is out of
date. Run a script again after changing the TypeScript it covers, and again
after changing the Rust. `npm run check:fixtures` runs all nine checks, and
so does CI.

`cloakiq-core::meetings` is the port of `electron/meetingDetect.ts`: the
rules, the reading of `tasklist /FO CSV /V /NH`, and a detector that polls
every five seconds and reports only changes. What the listing is on Windows
is `cloakiq-win::tasklist`.

`cloakiq-core::keys` is the port of `testApiKey` in
`src/pages/ApiSetupPage.tsx`: what each of the eight keys is tried with, and
what the user is told. The two keys the Electron app tries through its main
process (NVIDIA and Anthropic) are tried directly. What a network that fails
says is the app's own wording: the TypeScript shows what the browser or Node
said, which is "Failed to fetch" or a DNS error.

`cloakiq-core::unicode` reads text the way JavaScript does: `normalize("NFKC")`, `\p{L}` and `\p{N}`, and `toLowerCase` for the scripts the app meets. `scripts/gen-unicode-table.py` writes the table it uses, and the fixture leaves out the characters Node 20 and Node 22 disagree about, so both write the same file.

`cloakiq-core::resume` is the port of `src/lib/resume/*` and `src/lib/attachments.ts`: the answer a model gives about a resume becomes a profile (a tolerant JSON reader for answers that are fenced, quoted or cut off, the limits of each field, the merging into the form, the redaction of what is shown), the prompts, the choice of provider, and the files attached to a chat message.

`cloakiq-core::detector` is the port of `src/lib/questionDetector.ts`: the
same word lists (`detector_data.rs`), the same scores, the same reasons. The
prompts are the ones `src/lib/prompts.ts` builds, with their wording in
`prompts_data.rs`.

The provider clients (`cloakiq-core::provider`) build their requests and
read their answers through a small `Http` trait, so the stream fixture
records what the TypeScript sent and what came back and the Rust test
replays it with no network. The transport that speaks TLS is
`cloakiq-win::http`, on Windows' own HTTP stack: the proxy settings, the TLS
versions and the certificate store are the ones Windows itself uses, and the
workspace keeps its promise of no third-party dependency.

The speech stream is the port of `src/hooks/useInterviewAudio.ts`: the same
URL and its parameters, the same reading of the engine's messages, the same
keepalive, Finalize, silence warning and reconnect rules. It is not checked
against a fixture, because what it does is a conversation with a server
rather than a function of its input; it is tested with a scripted socket,
and the socket itself against a small WebSocket server.

## Roadmap

| Milestone | What it delivers |
| --- | --- |
| 0 | The workspace, the crates and the CI that builds them. Done. |
| 1 | The question detector in Rust, checked against the TypeScript one. Done. |
| 2 | The engine without an interface: the settings store, the AI providers with their fallback and health rules, the prompts, audio capture and the Deepgram stream, screen capture, hotkeys and stealth. Done. |
| 3 | The interface in Slint: the overlay, the settings panels, notes, export, attachments and About. Done: every screen is drawn in Slint and wired to `cloakiq-flow`, and `cloakiq-app` is the Windows side of the platform. |
| 4 | Parity: every feature of the Electron app has its Rust counterpart, both apps stand alone, and the Rust app imports the Electron store. Done: the resume reader reads DOCX, PDF and images against the fixture, the card and the attach button are wired through `cloakiq-flow` and drawn in Slint, and the whole workspace is checked in CI. |
| 5 | Packaging: the `.exe` artifacts of both apps and the release. Done: every push builds the windowed app in release and zips it with the command-line build, and a tag adds that zip to the release beside the Electron installer. |

## Decisions

- **Each app stands alone.** The Rust app has every feature and its own
  DPAPI-protected store. Nothing in it needs the Electron app to be installed.
- **Settings come across once.** On its first run the Rust app offers to import
  the Electron app's store if it is there, and Settings has an *Import from the
  Electron app* action for later changes. The two apps never write the same
  file, so neither can damage the other's data.
- **The store is sealed by Windows, not by a key of the app's own.** The
  Data Protection API opens what it sealed for the same signed-in user on
  the same machine and for nobody else, so there is no key to type in, to
  lose or to back up. A fixed extra value is mixed in, so a blob copied out
  of the store is not opened by another program that merely calls the same
  API for the same user.
- **The interface is Slint** (version 1.19.1), with the AboutSlint notice in
  the About screen. Slint is free for desktop applications under its
  royalty-free licence when that notice is shown; the application's own files
  stay MIT. iced was the fallback and is not used. The reasons are in
  `docs/evaluation-rust-desktop.md` until that folder is removed.
- **The provider clients do not know about the network.** Each one builds a
  request and reads an answer through the `Http` trait, so the same code is
  checked against the TypeScript with recorded responses. A request carries a
  stop flag that the transport looks at before it sends and between the
  pieces it reads; that is what lets the hedge stop the request that lost,
  and the user stop an answer in the middle.
- **The transport runs each request on a thread of its own.** That thread
  is the only one that touches the request's Windows handles, and the thread
  that asked for the answer never blocks in Windows: it waits for the next
  piece and gives up the moment the request is stopped or its time is up.
  Closing a handle from another thread while Windows is using it is not
  safe, so a request that was given up on is left to end on its own (the
  per-step limits see to that) and then closes itself. Each read asks for
  exactly what Windows says is there: a read that asks for more waits until
  the buffer is full or the answer is over, which is the end of streaming.
- **The speech stream runs on Windows' own WebSocket.** A reader thread
  and a writer thread do the talking to Windows, because a WinHTTP receive
  waits for the server for as long as it is silent and cannot be given a
  limit; the session thread only hands messages over and waits for them with
  the timeout it was given. Closing sends a close frame, which the server
  answers, and that answer is what ends a receive that was waiting: Windows
  does not allow a handle to be closed while a call on it is in progress. A
  server that does not answer is given up on after three seconds, and
  whoever is still in a call closes the handles when it returns.
- **Audio is captured with WASAPI loopback and resampled to 16 kHz.** The
  capture is the mix of the default playback device, as `getDisplayMedia`
  gives the browser. It then goes through the same gain and compressor
  settings as the Electron app's audio graph, is averaged down to the rate
  the speech model expects, and is sent in frames of 160 samples.
- **The hotkeys live on a thread of their own.** Windows gives a hot key
  to the thread that registered it, and to no window, so a thread registers
  the nineteen keys and listens for them. The interface is not in the path:
  a key pressed while a fullscreen browser has the focus arrives all the
  same, and the window never has to be focused. A key another program holds
  is left out and named, as the Electron app reports it; the rest are
  registered all the same.
- **A key test is the cheapest request the provider has.** A one-token
  answer, a listing of models, or a second of silence for the speech key.
  The time it may take is the Electron app's (10 s, 15 s for NVIDIA, 30 s
  for Anthropic); when it is up, the request is stopped, which the
  transport notices within 20 ms.
- **The hedge runs its two requests on two threads.** The first is the
  normal chain, the second is one provider with no fallback, and the thread
  that asked for the answer decides which of them is shown. Neither request
  waits for the other, and text from the one that lost is never shown.

## What is not here yet

- **An installer for the Rust app.** The `rust-installer` CI job uploads a
  portable zip, `CloakIQ-<version>-rust-win-x64.zip`, with `cloakiq-app.exe`
  and `cloakiq.exe` in it. The Electron app has a setup program; the Rust app
  is unpacked and run. A real installer for it is not written.
