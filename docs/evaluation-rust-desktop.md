# Should the Windows app be rewritten in Rust?

An evaluation, written on 21 December 2026 against CloakIQ 4.1.0. No code was
changed for it.

## Verdict

**Not now, and not as a full rewrite.** The shell's language is not what limits
the product. The app's value comes from three Windows behaviours that already
work — the overlay is left out of screen capture, it hears the call's audio, and
it stays out of the taskbar — and from the answer pipeline behind them. None of
those is slow or blocked by Electron.

If the goal is a smaller download and less memory, the only migration that keeps
the interface and its tests is **Tauri v2**: the same React renderer in the
system's WebView2, with the main process in Rust. That should start with a
two-to-three-week spike on the five Windows behaviours listed below, with a
pass/fail result for each. A pure-Rust interface (iced, egui, Slint) means
rewriting about 15,000 lines of UI and losing the 408 automated checks that
caught the regressions of the last two releases; I would not recommend it.

## What the app depends on today

Electron 28.3.3 (Chromium 120), React 18.3.1, about 17,000 lines of TypeScript
and TSX, 11 runtime dependencies.

| Part | Lines | What it uses |
| --- | --- | --- |
| Main process (`electron/`) | ~2,000 | Window flags, stealth, hotkeys, screenshots, audio source, meeting detection, IPC |
| Renderer (`src/`) | ~15,000 | Seven provider adapters with streaming, failover and hedging; model timing; prompts; resume parsing; the whole interface |
| Gates | — | `npm run check`: type-check, 182 unit tests, 226 smoke tests, bundle, stealth guard |

The main process relies on these platform services:

- **Capture exclusion.** `setContentProtection` plus a direct `user32.dll` call
  to `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` through koffi, a
  fallback to `WDA_MONITOR`, and a read-back with `GetWindowDisplayAffinity`.
- **Window.** Transparent, frameless, always on top, created as a tool window
  and kept off the taskbar, shown without taking focus, hidden by opacity.
- **Mouse.** `setIgnoreMouseEvents` toggled from a hit-test in the renderer,
  with a pointer-position heartbeat from the main process.
- **Audio.** `setDisplayMediaRequestHandler` with `audio: "loopback"` (all
  system audio), then an AudioWorklet at 16 kHz in 10 ms frames to a Deepgram
  WebSocket (`endpointing` 300 ms, `utterance_end_ms` 1100).
- **Screenshots.** `desktopCapturer` for the display under the pointer, 1600 px
  wide, JPEG at 85%.
- **Hotkeys.** `globalShortcut`, registered from the main process.
- **Meeting detection.** The list of running programs.

## The options

| | Electron (today) | Tauri v2 | Pure-Rust interface |
| --- | --- | --- | --- |
| Renderer | Bundled Chromium 120 | WebView2 (already on Windows 11 and current Windows 10) | None — the UI is rewritten |
| Download | 91 MB build artifact (the 4.1.0 branch build) | Much smaller; not measured here | Much smaller; not measured here |
| Interface work | None | None — the same React code | All of it |
| Capture exclusion | `setContentProtection` + direct Win32 call + read-back | `content_protection(true)` (tao PR #551) | A `windows`-crate call |
| System audio | `getDisplayMedia` loopback | No WebView2 equivalent — Rust WASAPI loopback (cpal 0.18.2) | Rust WASAPI loopback |
| Click-through | `setIgnoreMouseEvents` + renderer hit-test | `set_ignore_cursor_events` (whole window) + the same hit-test | Win32 or winit |
| Screenshots | `desktopCapturer` | Windows.Graphics.Capture or GDI, from Rust | Same |
| Hotkeys | `globalShortcut` | `tauri-plugin-global-shortcut` | `RegisterHotKey` |
| Tests | 408 checks | Renderer checks stay; main-process tests are rewritten | All rewritten |

### Tauri v2 — the realistic migration

Tauri 2.13.1 is the current stable release (12 December 2026). The renderer
would be kept as it is; `electron/` would be replaced by a Rust crate. What has
to be proven on Windows before committing:

1. **Capture exclusion** through `content_protection`, with the same read-back.
2. **Loopback audio** through WASAPI into Deepgram at no worse latency than the
   AudioWorklet path. Either the WebSocket moves to Rust, or PCM is streamed to
   the renderer and the existing socket code is kept.
3. **Click-through toggling without artefacts.** The app toggles it every time
   the pointer enters or leaves the overlay. Third-party reports describe black
   areas in transparent windows on Windows 10 with frequent toggling
   (tauri#15947) and on long-lived Windows 11 windows (tauri#16341). This is
   exactly the app's usage pattern.
4. **No taskbar entry and no focus stealing.** Tauri has `skip_taskbar`; the
   tool-window style, the AppUserModelID and `SW_SHOWNA` need the `windows`
   crate (release 101, 30 November 2026).
5. **Screenshots** of the display under the pointer, without the overlay.

Two more items are not blockers but need a decision: the seven provider adapters
either stay in the WebView (each provider's CORS policy must allow the WebView2
origin) or move to Rust with `reqwest` — the NVIDIA and Anthropic proxies
already run outside the renderer, so those two are Rust work in any case. And
the installer must bootstrap the WebView2 runtime on machines that lack it.

A third-party capability review of Tauri 2.12.5 on Windows found "no concrete
blocker" for a transparent, always-on-top, click-through, content-protected
overlay, with the transparency caveats above. Treat it as a lead, not as
evidence.

### A pure-Rust interface — not recommended

| Toolkit | Latest release | Fit |
| --- | --- | --- |
| iced | 0.14.0 (Dec 2025) | Transparent windows under the wgpu backend were unsupported because of a `CompositeAlphaMode` misconfiguration (issue #2087, closed — the fix needs confirming). No syntax highlighting. A different layout model from the current CSS. |
| egui | 0.38.1 (Dec 2026) | Transparency works. Immediate-mode layout; every screen is rebuilt by hand. Weaker text input. The look changes completely. |
| Slint | 1.19.1 (Nov 2026) | The closest to a declarative UI, with a software renderer and good text. The repository lists GPL-3.0 for the toolkit and a “Slint Royalty-free” licence for applications; that licence is not OSI-approved, while this repository is MIT. Needs a legal read before it is considered. |

All three drop react-markdown, syntax highlighting, framer-motion and the jsdom
smoke suite. My estimate for one experienced developer to reach parity, including
the small-window, wrap and click-through behaviours fixed in 4.0.0 and 4.1.0, is
six to twelve months. That is an estimate, not a measurement.

## Findings that apply whatever the shell is made of

- **Remote Desktop sessions are untested.** Microsoft's documentation says the
  display-affinity functions work "only when the Desktop Window Manager (DWM)
  is composing the desktop" and give no guarantee. Chromium's current code
  skips capture exclusion in a remote session unless the feature
  `AllowWindowCaptureExclusionInRemoteSessions` is enabled; it is disabled by
  default in Chromium, and Electron's documentation describes how to switch it
  off, so it is on there. Electron 28.3.3 has no such gate — `SetContentProtection`
  calls `SetWindowDisplayAffinity` directly
  (`shell/browser/ui/views/native_window_views.cc`, lines 1270–1274) — so on
  the current app the behaviour over RDP is decided by Windows alone. The
  read-back reports the flag, not whether DWM is honouring it. **One test on a
  real Remote Desktop setup is worth doing regardless of any rewrite**, and the
  question must be re-asked on every Electron upgrade.
- **Older Windows.** Before Windows 10 version 2004, `WDA_EXCLUDEFROMCAPTURE`
  behaves as `WDA_MONITOR`: the window turns black in a capture instead of
  disappearing. The app already falls back.
- **Limits no API closes.** Third-party research reports that `PrintWindow`
  reads the window regardless of the flag, that code at or below the display
  driver can read the pixels, and that a camera pointed at the monitor always
  works. The README's "Invisible to screen capture" claim should be read
  together with [SECURITY.md](../SECURITY.md).

## Where Rust would pay off without a rewrite

- **On-device transcription.** Interview audio is sent to Deepgram today. A
  Rust sidecar running a local model (for example sherpa-onnx 2.0.4 or
  Parakeet through `parakeet-rs`) would keep the audio on the machine. That is
  a privacy feature users can see, and it is the strongest argument for Rust in
  this product.
- **A native audio path**, if the `getDisplayMedia` loopback ever proves flaky
  on a Windows build.

## Recommendation

1. Keep Electron for the 4.x line.
2. Run the five-item Tauri spike (two to three weeks, one Windows machine).
   Any failed item ends the migration; all five passing makes it a six-to-ten-
   week project, by my estimate.
3. Test the overlay in a Remote Desktop session and record the result in
   SECURITY.md.
4. Consider the local-transcription sidecar as the first Rust component.

## Sources

- Microsoft Learn, *SetWindowDisplayAffinity*:
  <https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity>
- Electron, *BrowserWindow — setContentProtection*:
  <https://www.electronjs.org/docs/latest/api/browser-window>
- Electron 28.3.3 source, `native_window_views.cc`:
  <https://github.com/electron/electron/blob/v28.3.3/shell/browser/ui/views/native_window_views.cc>
- Chromium source, `desktop_window_tree_host_win.cc` and `views_features.cc`:
  <https://github.com/chromium/chromium/blob/main/ui/views/widget/desktop_aura/desktop_window_tree_host_win.cc>,
  <https://github.com/chromium/chromium/blob/main/ui/views/views_features.cc>
- Tauri releases and tao PR #551: <https://github.com/tauri-apps/tauri/releases>,
  <https://github.com/tauri-apps/tao/pull/551>
- Third-party Tauri overlay review:
  <https://github.com/AbdulmajeedAlOmari/tarnished-tactician/issues/3>
- cpal releases and loopback issues: <https://github.com/RustAudio/cpal/releases>,
  <https://github.com/RustAudio/cpal/issues/251>,
  <https://github.com/RustAudio/cpal/issues/476>
- iced 0.14.0 and issue #2087: <https://github.com/iced-rs/iced/releases/tag/0.14.0>,
  <https://github.com/iced-rs/iced/issues/2087>
- egui 0.38.1: <https://github.com/emilk/egui/releases>
- Slint 1.19.1 and licences: <https://github.com/slint-ui/slint/releases>,
  <https://github.com/slint-ui/slint/tree/master/LICENSES>
- windows-rs release 101: <https://github.com/microsoft/windows-rs/releases>
- Third-party research on display affinity: <https://www.ioactive.com/the-drm-flag-that-isnt-drm/>,
  <https://sudonull.com/window-protection-from-screenshots-windows-macos-linux>
- sherpa-onnx: <https://github.com/k2-fsa/sherpa-onnx/releases>
