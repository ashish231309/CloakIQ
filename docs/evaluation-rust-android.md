# Can CloakIQ run on Android, in Rust?

An evaluation, written on 21 December 2026 against CloakIQ 4.1.0. No code was
changed for it.

## Verdict

**The desktop product cannot be carried over to a phone, in Rust or in anything
else.** Two of its three pillars fail on Android:

- The call's audio cannot be captured on the device that is running the call.
- The overlay cannot disappear from a shared screen; Android blacks it out.

The third pillar — staying out of the way — is weaker too, because Android
shows a green microphone indicator, a persistent notification and a sharing chip
that Windows does not. Rust is not the constraint; the platform is.

Two narrower Android products are possible and worth considering: an
**in-person companion** (the phone on the table hears the room and shows the
answers) and a **second screen** (the Windows app sends the transcript and the
answers to the phone over the local network). Neither needs Rust to be
evaluated. If a phone version is still wanted, the first step is a two-week
native Kotlin spike on a physical device, not a Rust project.

## The three pillars, on Android

| Pillar | Windows today | Android | Result |
| --- | --- | --- | --- |
| Hidden from screen share | `WDA_EXCLUDEFROMCAPTURE`: the window is left out of the captured frame and the app behind shows through | `FLAG_SECURE` (API level 1, value 8192, no permission): the window is black in screenshots, recordings, MediaProjection (what meeting apps use to share the screen) and single-app sharing (Android 14+). It is also blank in Recents and on untrusted displays | Works in principle, but the other party sees a black rectangle, not nothing |
| Hears the interviewer | System-audio loopback of the call | `AudioPlaybackCaptureConfiguration` (Android 10+): needs `RECORD_AUDIO`, a MediaProjection consent, and the playing app must use `USAGE_MEDIA`, `USAGE_GAME` or `USAGE_UNKNOWN` and allow capture. Voice-call audio (`USAGE_VOICE_COMMUNICATION`) is not capturable | Fails when the call runs on the same phone |
| Out of the way | No taskbar entry, no focus stealing, no indicators | An overlay needs `SYSTEM_ALERT_WINDOW` ("Display over other apps"), granted by hand in Settings. Microphone use shows a green indicator; a projection shows a persistent notification and, from Android 15 QPR1, a status-bar chip; a foreground service notification is mandatory | Weaker, and visible to anyone looking at the phone |

Two points are uncertain and must be measured on a device:

- Third-party sources disagree on what a capture sees while a `FLAG_SECURE`
  window is on top: one says only that window's area goes black, another says
  the whole projected frame does. Either way the interviewer sees something
  where the overlay is.
- No source I found combines a system-wide overlay with `FLAG_SECURE` and tests
  it against a real Zoom or Meet share.

## What the toolkits can and cannot do

- **Tauri v2** (2.13.1 stable; Android supported). On Android a Tauri window is
  an activity — "creating another window still launches a separate activity",
  using Activity Embedding on Android 12L and later — not a floating overlay.
  Content protection is a Windows and macOS feature; nothing in the mobile
  documentation suggests an Android equivalent. `transparent: true` on Android
  was reported to produce a white screen (issue #9408, from the 2.0 beta,
  closed). To get an overlay, a native Kotlin `Service` must call
  `WindowManager.addView` with `TYPE_APPLICATION_OVERLAY` and `FLAG_SECURE`,
  hosting an Android `WebView` if the React interface is to be reused. Tauri
  would supply the Rust core and the UI shell; the two features that matter
  would be Kotlin.
- **iced** has no Android support (tracking issue #891, closed; no Android code
  in the tree).
- **egui** runs on Android through winit and `android-activity`, with open
  issues for the on-screen keyboard, IME and safe areas. It is activity-based,
  so the overlay is still JNI or Kotlin work.
- **Slint** supports Android (`api/rs/slint/android.rs` and Android demos are in
  the repository), with the same overlay limitation and the licence question
  noted in the desktop evaluation.

So "Rust on Android" reduces to "Tauri for the shell, Kotlin for the overlay
and the audio". The alternative is no Rust at all: Kotlin with a `WebView`.

## Background limits

- From Android 14 (API 34) a foreground service of type `mediaProjection` must
  be running before `getMediaProjection()` is called, and the consent token is
  single-use.
- The service must declare its types (`microphone`, `mediaProjection`) and the
  matching permissions.
- A projection stops when the screen locks, and the user can stop it from the
  notification.
- The microphone cannot be shared with the meeting app: Android lets only
  certain privileged apps capture concurrently and silences the others instead
  of refusing them.

## Distribution

The realistic path is a sideloaded APK. Google Play's policies are a serious
obstacle: *Deceptive Behavior* covers apps "that attempt to deceive users or
enable dishonest behavior" and "hidden, dormant or undocumented features and
any technique to evade app review", and the *AI-Generated Content* policy lists
"content that can deceive users or enable dishonest behaviors" as a violation.
An app whose stated purpose is to be invisible while a candidate is being
assessed is, in my reading, at high risk of rejection or removal. The overlay
permission itself is one Google scrutinises because of overlay malware, and
Android 12 added `HIDE_OVERLAY_WINDOWS` so other apps can block overlays. This
is a judgement about policy, not a legal opinion.

## What could work

**An in-person companion.** The phone lies on the table, the microphone hears
the room, the answers appear on the phone. Nothing is shared, so invisibility
does not matter and the overlay permission is only a convenience. This is a real
product for in-person interviews; it does not need `FLAG_SECURE` or
MediaProjection, only `RECORD_AUDIO` and a foreground service.

**A second screen.** The Windows app keeps doing everything it does today and
sends the transcript and the answers to the phone over the local network. The
phone shows them. The shared screen is still the PC's, with the overlay left
out of the capture. The benefit is that the answers are on a device nobody else
can see; a small native or web client is enough, and Rust is not needed.

## If a phone version is still wanted

A time-boxed spike, in Kotlin, on a physical phone:

1. A `TYPE_APPLICATION_OVERLAY` window with `FLAG_SECURE`, shown over a meeting
   app.
2. A real Zoom or Meet screen share, with a second device watching: record what
   the other party sees — a black rectangle, the whole frame black, or nothing.
3. `AudioPlaybackCaptureConfiguration` against the meeting app's audio: can any
   of it be captured? And the microphone while the meeting app holds it.
4. A list of every indicator the system shows (microphone dot, notifications,
   chip).

Two weeks. Only if the results are acceptable does the choice between Tauri and
a plain Kotlin/WebView app arise.

## Sources

- Android Developers, *WindowManager.LayoutParams — FLAG_SECURE*:
  <https://developer.android.com/reference/kotlin/android/view/WindowManager.LayoutParams>
- Android Developers, *Secure sensitive activities*:
  <https://developer.android.com/security/fraud-prevention/activities>
- Android Developers, *Capture video and audio playback*:
  <https://developer.android.com/media/platform/av-capture>
- Android Developers, *AudioPlaybackCaptureConfiguration*:
  <https://developer.android.com/reference/kotlin/android/media/AudioPlaybackCaptureConfiguration>
- Android Developers, *Foreground service types are required*:
  <https://developer.android.com/about/versions/14/changes/fgs-types-required>
- Tauri, *Multi-window on mobile*: <https://v2.tauri.app/learn/mobile-multiwindow/>
- Tauri issue #9408: <https://github.com/tauri-apps/tauri/issues/9408>
- Third-party feasibility notes on an Android overlay:
  <https://github.com/omniship-labs/eyeread.in/issues/70>
- Third-party summaries of `FLAG_SECURE` and MediaProjection:
  <https://blog.ostorlab.co/understanding-android-flag-secure-screen-security.html>,
  <https://yinkoshield.com/knowledge-center/mobile-runtime-attacks/screen-capture-attacks/>,
  <https://commonsware.com/Q/pages/chap-otherchanges-002.html>
- Android Open Source Project, *Concurrent capture*:
  <https://source.android.com/docs/core/audio/concurrent>
- Google Play, *AI-Generated Content policy*:
  <https://support.google.com/googleplay/android-developer/answer/14094294>
- Third-party summary of the *Deceptive Behavior* policy:
  <https://www.appsubmitter.io/app-rejection-guides/google-play-deceptive-behavior-policy/>
- iced Android tracking issue #891: <https://github.com/iced-rs/iced/issues/891>
- egui Android issues: <https://github.com/emilk/egui/issues/7748>,
  <https://github.com/emilk/egui/issues/5590>
