# CloakIQ — progress log

A running log of the work: the 4.0.0 features, one section per feature in the
order they were added, then 4.1.0. Every feature is finished with the same
checks:

| Check | Command |
| --- | --- |
| Type-check | `npm run typecheck` |
| Unit tests | `npm test` |
| Smoke tests | `npm run test:smoke` |
| Bundle | `npm run build` |
| Stealth guard | `npm run check:stealth` |

`npm run check` runs all five in order.

## Test suites

The 4.0.0 work started with the tests the later features are checked against.

- Branch `arena/2ccb674d-cloakiq`, base commit `91364c9` (merge of the 3.5.2
  working tree into `main`). The tree was clean at the start; nothing was
  reverted, reset or cleaned. The app version was 3.5.2.
- Toolchain: Node 22.22.3, npm 10.9.8, Electron 28.3.3, electron-vite 2.3.0,
  electron-builder 25.1.8, TypeScript 5.9.3, React 18.3.1, Tailwind 3.4.19,
  Vite 5.4.21, esbuild 0.21.5, jsdom 25.0.1, zustand 5.0.11,
  framer-motion 11.18.2, koffi 2.15.1.
- Sandbox install: `npm install --ignore-scripts --no-audit --no-fund`
  (post-install scripts fail here; the CI runner uses `npm ci`).
- `scripts/run-tests.mjs` — bundles `tests/**/*.test.ts(x)` with esbuild and
  runs them with `node --test`. `npm test -- <filter>` runs a subset.
- `tests/ai/fallback.test.ts` — 13 behaviour checks of `streamWithFallback`
  against the real module with stubbed providers, plus one `todo` for the
  vision-order bug fixed with the provider fallback below.
- `tests/stealth/stealth.test.ts` — 8 checks of `electron/stealth.ts` with a
  fake window and a fake native `SetWindowDisplayAffinity` (test-only hook
  `__setNativeApiForTests`), plus the four build markers.
- `scripts/smoke.mjs` + `tests/smoke/app.smoke.tsx` — jsdom suite that boots
  the real renderer against a stubbed bridge and network: 20 checks.
- `scripts/check-stealth.mjs` — marker guard (4 markers must be present;
  updater and native dialogs must be absent).
- `tests/stubs/electron.ts` — `electron` stand-in for the unit tests.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 21 pass, 1 todo, 0 fail |
| Smoke tests | 20 pass, 0 fail |
| Bundle | pass (`out/main/index.js` 33,951 B, `out/preload/index.js` 6,083 B) |
| Stealth markers | `setContentProtection` ×2, `user32.dll` ×1, `SetWindowDisplayAffinity` ×17, `[CloakIQ Stealth]` ×5 |

The stealth guard's “no updater” half fails at this point by design: the
updater is removed next.

## Remove the updater

Removed every update screen and all update code.

- `electron/main.ts`: the `electron-updater` import and the whole Auto Updater
  block at the end of `app.whenReady` (logger, six event handlers, three IPC
  handlers, the 3-second start-up check). Nothing before it was reordered. The
  main bundle shrank from 33,951 B to 31,280 B.
- `electron/preload.ts`: the eight updater bridge methods; the unused
  `getDesktopSources` bridge method.
- `electron/ipc.ts`: the unused `cloakiq:get-desktop-sources` handler and its
  `desktopCapturer` import (no capture call without a user).
- `src/App.tsx`: the update banner, the full-screen animation wrappers, the
  event subscriptions and the five update state values.
- `src/components/UpdateAnimation.tsx`: deleted.
- `src/components/HomeSettingsPanel.tsx`: the “Check for updates” button and
  its state; the version label stays.
- `src/env.d.ts`: the eight update typings and `getDesktopSources`.
- `package.json` / `package-lock.json`: `electron-updater` and `electron-log`
  removed (10 packages fewer).
- `electron-builder.yml`: the `publish` block removed.
- `README.md`, `SECURITY.md`, `.github/workflows/build.yml`: reworded for
  manual installs; no `latest.yml` or blockmap uploads.

Searches afterwards: `electron-updater`, `electron-log`, `autoUpdater`,
`quitAndInstall`, `checkForUpdates`, `UpdateAnimation`, `update-available`,
`update-progress`, `update-downloaded`, `update-error`, `download-update`,
`install-update`, `check-update` — zero hits in `electron/`, `src/`,
`package.json` and `electron-builder.yml`. The only remaining “update” names
are `update-shortcuts`, `updateSettings`, `updateShortcuts`, `updateHotkeys`
and local variables.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 21 pass, 1 todo, 0 fail |
| Smoke tests | 21 pass, 0 fail (includes “no update bridge method was called”) |
| Bundle | pass (main 31,280 B, preload 4,530 B) |
| Stealth guard | pass — 4 markers present, no updater, no native dialogs |

## Fall back to another provider on any error

`streamWithFallback` now moves to the next configured provider on **any**
failure before the first token, not only on HTTP 429.

- `src/lib/ai/types.ts`: `ApiError(message, status, provider)` (status 0 =
  transport failure), `toTransportError`, `isAbortError`, `apiErrorStatus`;
  `rateLimitError` is a thin wrapper. `AIRequestOptions` gains `userSignal`
  (the caller's own controller, so a user cancel is told apart from the 60 s
  timeout) and `reasoningEffort`, used by the live-answer changes below.
- All seven providers throw `ApiError` with the HTTP status and wrap `fetch`
  failures with `toTransportError`.
- `src/lib/ai/index.ts`: any error before the first token → next candidate;
  the two guards stay (text already shown, user cancel). `onFallback` fires
  when the next provider is chosen, with `reason: "error" | "quota" | "vision"`,
  the message and the status; `describeFailure` builds the short notice text
  (“Groq error 500 — this answer used gemini instead”). With a screenshot,
  every vision-capable provider is tried before any blind one. When all fail,
  `AllProvidersFailedError` shows the first cause on line 1 and lists the rest
  on line 2; with a single key it adds a hint that no other provider is
  configured.
- `src/lib/ai/health.ts` (new): a provider that failed with 401, 403 or 404 is
  remembered for ten minutes, or until its key or model changes, and sorted
  behind the healthy ones. 429 and 5xx are not remembered.
- `src/pages/Home.tsx`: passes `userSignal`, uses the new notice text, renders
  a multi-line error.
- `src/components/HomeSettingsPanel.tsx`: the toggle is now “Auto-switch
  provider on errors”.
- `src/lib/resume/analyze.ts`: passes its cancel signal as `userSignal`.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 31 pass, 0 fail (22 fallback, 1 health memory, 8 stealth) |
| Smoke tests | 25 pass, 0 fail (adds: 500 falls back and says why; all-fail shows the first cause and lists the rest) |
| Bundle | pass |
| Stealth guard | pass |

## Faster live answers

Every step is covered by a test.

- **Per-answer latency log.** `src/lib/latency.ts` (new) keeps a rolling
  log of the last 50 calls (`detectedAt`, `requestAt`, `firstTokenAt`,
  `doneAt`, provider, model, `fallback`, `reason`, `hedged`) with derived
  `firstTokenMs`, `totalMs`, `detectToRequestMs`, a median and the footer text.
  `src/store/useStore.ts` gains `LatencyRecord`; each `QAPair` in the session
  list and in history carries its record. The answer card shows “0.9 s · groq”;
  `src/components/SpeedLog.tsx` (new) lists the last 50 calls with the median
  in Settings → More; the history session summary shows “Median first word”.
  Chat answers are recorded too.
- **No hidden reasoning on the default path.** `src/lib/ai/groq.ts` sends
  `reasoning_effort` to gpt-oss models only (anything else is a 400). Live
  answers and follow-ups send `low`; Screen Analysis and Chat keep `medium`.
- **React to the engine's end-of-speech.** `useInterviewAudio` now counts
  Deepgram's `UtteranceEnd` and `speech_final` (`endOfSpeech`) and
  `utterance_end_ms` is 1100. `Home.tsx` starts the answer 400 ms after
  end-of-speech when the text passes the detector; new words during the grace
  period cancel it; a 3-second idle timer, re-armed on every transcript
  change, still fires when the engine sends nothing.
- **Question detector.** `src/lib/questionDetector.ts` (new): question
  mark or question opener (English and Hinglish), task prompts, at least four
  words, fillers rejected, statements that merely contain “question” rejected,
  conversational lead-ins stripped. 66 sample sentences in
  `tests/questionDetector.test.ts`. Non-questions are kept (capped at 600
  characters) as context for the next question and for Ctrl+0.
- **Show the answer when it arrives.** Setting `autoJumpAnswers` (default
  on): a new automatic answer takes the view when the user is on the newest
  page and has not scrolled or interacted for 2 s; otherwise it waits behind
  the “N new” badge. Rule in `src/lib/autoJump.ts` (new).
- **A fast default with speed labels.** `src/lib/ai/speed.ts` and
  `src/lib/ai/measure.ts` (new): after a key is tested, a tiny prompt is timed
  against every model of that provider and the first-token time is stored in
  `settings.modelSpeed` (keyed `provider:model`). Labels: Fast < 800 ms,
  Balanced 800–1600 ms, Slow > 1600 ms, with the measured value. Unless a
  model was chosen by hand (`settings.modelChosen`), the live default becomes
  the fastest measured standard-quality model; Settings offers “Use fastest”.
- **16 kHz audio in 10 ms frames.** The AudioContext is created at
  16 kHz and the worklet target is 160 samples (was 4,800); Deepgram is told
  the real context rate. Setting `audio16k` (default on). If the browser
  refuses or ignores 16 kHz, the previous path is used automatically.
- **Hedge slow answers.** `streamWithHedge` in `src/lib/ai/index.ts`:
  after 3 s without a first token a second identical request starts (next
  configured provider that can take the request, otherwise the same one);
  the first token wins and the loser is aborted, so two texts can never
  interleave. Never after a failure; live and screen answers only; setting
  `hedgeAnswers` (default on).
- `streamWithFallback` now reports every attempt (`onAttempt`) and orders
  stand-ins by measured speed; `candidateOrder` is shared with the hedge.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 66 pass, 0 fail (23 fallback incl. the health memory, 8 stealth, 11 hedge, 5 detector, 8 speed, 6 latency, 5 auto-jump) |
| Smoke tests | 48 pass, 0 fail (adds the live path: end-of-speech trigger, small talk ignored, auto-jump and badge, UtteranceEnd, idle timer, 16 kHz and its two fallbacks, reasoning effort, footer, speed log) |
| Bundle | pass |
| Stealth guard | pass (4 markers, no updater, no native dialogs) |

Not measurable in this environment (no access to the model providers): how
much sooner the first token arrives with low reasoning, and the ten-question
blind comparison that confirms the default model. Both need a real key on a
Windows machine.

## A smaller live prompt, warm connections and a visible question

Each item has a test.

- **Pre-open the connection.** The interview screen now warms every
  configured provider (not only the chosen one) when a session starts, and
  refreshes them every four minutes; a fallback warms the provider that is
  about to answer before its request goes out. Nothing is contacted at app
  start — only once the user enters an interview.
- **Trim the prompt.** `buildLiveInterviewPrompt` uses a compact context:
  the job description is capped at 350 characters, the resume facts at
  220/200/450/450/150/120 characters (summary, skills, experience, projects,
  education, certifications) with contact fields left out, and a technical
  question gets only the working facts plus a one-line facts rule. Rules that
  were stated twice are stated once and the spoken rules are condensed; chat
  sends the last four messages. Screen Analysis, Chat and follow-ups keep the
  full context. Measured with the 3.5.2 prompt on the same inputs (tokens =
  characters / 4):

  | Input | 3.5.2 | 4.0.0 |
  | --- | --- | --- |
  | Typical resume, technical question | 1,092 | 751 (−31 %) |
  | Typical resume, personal question | 1,101 | 816 (−26 %) |
  | Maximum-size resume, technical question | 2,823 | 926 (−67 %) |
  | Maximum-size resume, personal question | 2,832 | 1,053 (−63 %) |
  | No session | 493 | 407 (−17 %) |

  Every live prompt is at or below 1,200 tokens; the rules that shape a spoken
  answer are unchanged (checked in `tests/prompts.test.ts`).
- **Show partial words.** The hook keeps finalised and interim words
  apart (`liveFinal` / `livePartial`); the live bar shows interim words in
  lighter italics, and the automatic trigger refuses to fire until at least
  one word has been finalised. Ctrl+0 still sends what is on screen.
- **Reconnect visibly.** A dropped socket shows “Reconnecting…” in the
  live bar, the accumulator and the buffered audio are cleared when the new
  socket opens (nothing is transcribed twice), and a `KeepAlive` message goes
  out every 10 s so an idle stream is not closed. Any close that is not the
  hook's own is treated as a drop.
- **Labelled sections.** Coding answers are asked for “## Key steps”,
  “## Code” and “## Explanation” (live and screen paths). `src/lib/answerSections.ts`
  (new) splits such an answer and `src/components/AnswerSections.tsx` (new)
  renders each section as a collapsible block; an answer without headings is
  rendered exactly as before.
- **Finalize on Ctrl+0.** Manual send sends `{"type":"Finalize"}` and
  waits up to 500 ms for the final result, so the last words before the key
  press are part of the question; without a result in time it sends the words
  that were on screen.
- **Stream the question.** As soon as the finalised words look like a
  question they appear on a page of their own with a “Forming question” label
  and are updated as more words arrive; the answer fills in on that same page.
  A page is taken down again when the words stop looking like a question, when
  live mode stops, or when the connection drops.
- **Fastest healthy provider first.** `candidateOrder` orders the
  stand-ins by measured first-token time — of the model the stand-in would
  actually use, then of the provider's fastest measured model — with
  unmeasured providers after the measured ones in the default order. Health,
  vision capability and the user's chosen provider still come first.
- **Pending marker.** The chip in the live bar reads “Listening”,
  “Forming question” or “Answering” (and “Reconnecting…” while the socket is
  down).
- **Question markers.** A detected question in the live transcript
  carries a “Q” marker and is tinted with the accent colour; small talk stays
  neutral. The accent is a single constant (`src/lib/theme.ts`), which the new
  look changes in one place.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 83 pass, 0 fail (adds 8 prompt, 9 fallback-order) |
| Smoke tests | 83 pass, 0 fail (adds warm-up, keepalive, reconnect, partial words, Finalize, forming page, sections, live-state chip, question marker, trimmed prompt, last four chat messages) |
| Bundle | pass |
| Stealth guard | pass (4 markers, no updater, no native dialogs) |

Not measurable in this environment: the effect of the shorter prompt and the
warm-up on real first-token time, and the 500 ms Finalize window against a
live Deepgram stream. Both need a real key on a Windows machine.

## First-word timing, model picker by speed, transcript export, answer size and votes

- **First-word time on every answer.** The answer footer reads
  “0.8 s to first word · groq · gpt-oss-20b”, turns red when a stand-in
  provider answered, and the same line is shown in History. The number is the
  Diagnostics record for that answer (`latencyFooter` in `src/lib/latency.ts`).
- **Model picker grouped by speed.** With measured timings the list is
  grouped Fastest / Balanced / Most capable with the measured milliseconds;
  without measurements it stays a plain list. The groups come from
  `groupModelsByTier` (`src/lib/ai/speed.ts`) and the setup page's model list
  uses the same grouping.
- **Transcript export.** `src/lib/export.ts` builds a plain-text timeline
  (header, every transcript line, every question and answer) and the main
  process writes it to Downloads under a generated name — no native dialog.
  The saved path is shown, and “Copy transcript” copies the same text. Both
  buttons are on the interview screen and in History.
- **Answer text size.** 12 / 16 / 20 / 24 px (default 16), saved with the
  settings and applied to the answer text, the chat thread and code blocks.
- **Thumbs up and down.** The vote is stored with the question and
  answer and with the saved session, shown in History, and counted locally in
  Settings. Nothing is sent anywhere.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 94 pass, 0 fail |
| Smoke tests | 105 pass, 0 fail |
| Bundle | pass |
| Stealth guard | pass (4 markers, no updater, no native dialogs) |

## Answer picker, language switch, opacity slider and notes after the call

- **Answer picker.** A list of the session's answers with search (question
  and answer text), a mark toggle (ten marks at most) and click-to-jump. Marks
  are saved with the session and History can show only the marked exchanges.
- **Language switch during a call.** A language list in the live bar
  (Deepgram's Nova-2 languages) reopens the transcription socket with the new
  language while audio keeps flowing; the Settings field stays as the custom
  code. The list is drawn in the overlay rather than a native dropdown.
- **Opacity in the live bar.** The slider moved from the answer header to
  the live bar and its value is saved; it is the same setting as the one in
  Settings.
- **AI notes after the call.** On End, Start over or leaving the
  interview screen, a transcript of at least 20 words is sent to the active
  provider for notes (summary, questions asked, how you answered, follow-ups,
  what to improve; long transcripts are trimmed to about 6,000 characters).
  The notes panel on the home screen has Regenerate and Clear, and the notes
  are saved with the history entry. Without an AI key the notes are skipped
  and the transcript is still saved.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 106 pass, 0 fail |
| Smoke tests | 151 pass, 0 fail |
| Bundle | pass |
| Stealth guard | pass (4 markers, no updater, no native dialogs) |

## Chat attachments and regular-call mode

- **Attachments in chat.** A paperclip on the chat input attaches PDF,
  DOCX, TXT and images, read on the device with the resume reader. Text is
  capped at 12,000 characters with a warning, images are sent like screenshots,
  and a chip shows the name and size. Files over 10 MB are refused with a
  message.
- **Regular-call mode.** The setup page chooses between a job interview
  and a regular call. A call sends no resume facts, asks for short talking
  points instead of first-person spoken answers, labels the speakers Caller and
  Callee (live bar, answer header, transcript export) and uses its own notes
  template.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 118 pass, 0 fail |
| Smoke tests | 176 pass, 0 fail |
| Bundle | pass |
| Stealth guard | pass (4 markers, no updater, no native dialogs) |

## Stealth self-check

`GetWindowDisplayAffinity` is read back after the flag is applied, on show /
focus / restore and every 30 s while the overlay is visible. A disagreement
applies the flag once more — once per window handle, never in a loop — and
logs a warning. Settings shows a shield (green when Windows confirms the flag,
red when it does not). There is no switch that turns stealth off.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 127 pass, 0 fail |
| Smoke tests | 179 pass, 0 fail |
| Bundle | pass |
| Stealth guard | pass (5 markers, no updater, no native dialogs) |

Not measurable in this environment: the Windows read-back against a real
`user32.dll` (the unit tests use a fake native call). It needs a Windows
machine.

## Meeting detection

`electron/meetingDetect.ts` runs `tasklist /FO CSV /V /NH` every 5 s on
Windows (a process listing, not a capture API) and reports Zoom, Teams, Webex,
Slack, Discord, WhatsApp, Lark and Chime; browsers are not watched in this
version. A meeting that starts shows an in-app prompt (“Meeting detected —
start listening?”) with an always-start setting, and a meeting that ends
offers to stop and save the notes. Listening starts only after the main
process reports `cloakiq:audio-ready`, so an automatic start never lifts the
capture exclusion in the middle of a call.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 137 pass, 0 fail |
| Smoke tests | 193 pass, 0 fail |
| Bundle | pass |
| Stealth guard | pass (6 markers, no updater, no native dialogs) |

Not measurable in this environment: the `tasklist` titles of the meeting apps
and the one-time screen-source warm-up that gates auto-start. Both need a
Windows machine with a real meeting.

## The new look

The overlay was rebuilt around three components; the top tab bar is gone.

- **Design tokens** (`src/lib/theme.ts`): one accent, Lime 500
  `oklch(76.8% .233 130.85)`; neutral grey surfaces; 0.5 px hairlines; no
  shadows; radii 20 (window) / 16 (card) / 24 (button); Red 500 for recording
  and errors. A test pins the values, and checks that no overlay component
  hard-codes the old violet.
- **Fonts are bundled.** Inter Tight Variable and JetBrains Mono Variable are
  packaged with the app (`@fontsource-variable/*`); the Google Fonts link is
  removed from `index.html` and `global.css`, so nothing is requested from a
  third party at start-up. Base size is 14 px.
- **Bottom bar** (`src/components/BottomBar.tsx`): Listen / Stop and Auto on
  the left; Answer, Screen and Chat in the middle; drag region, live state,
  timer, language, opacity, Hide, More and End call on the right.
- **Transcript panel** (`src/components/TranscriptPanel.tsx`): about 400 px
  wide beside the answer in a wide window, stacked above it in a medium one
  and hidden in a narrow one; question markers, speaker label, the current
  language and a Send button.
- **Answer panel** (`src/components/AnswerPanel.tsx`): status label
  (Ready / Listening / Forming question / Answering / Done), the “N new”
  badge, pager, text-size control, answer list, Clear, the quoted question,
  the answer, then latency, Copy and thumbs.
- **Settings** opens between the title strip and the bottom bar, so the call
  can still be ended while it is open.
- Kept as they were: the resize handles, minimise-to-logo, click-through, the
  opacity range and default, the pager and the follow-up box. The window title
  and tray tooltip are still “CloakIQ”, and there are still no native dialogs.
- The light setup screens (home, API keys, interview setup, audio setup) keep
  their own palette; the new look is for the overlay.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 143 pass, 0 fail (adds 6 theme) |
| Smoke tests | 207 pass, 0 fail (adds the bottom bar, the three layouts, the transcript toggle, the text-size control, the status label) |
| Bundle | pass (fonts in `out/renderer/assets`) |
| Stealth guard | pass (6 markers, no updater, no native dialogs, fonts bundled, no font host in the page or stylesheet) |

Not measurable in this environment: how the new layout looks on a real screen
at each window size (there is no browser here, only jsdom), and the legibility
of the 14 px base on a high-DPI display.

## Version 4.0.0, workflow and release

- **Version.** `package.json` and `package-lock.json` are at 4.0.0. The font
  packages are build-time dependencies, so they are not packed into the app a
  second time. `electron-builder.yml` has no publish block and keeps
  `artifactName: CloakIQ-${version}-setup.${ext}`, which now yields
  `CloakIQ-4.0.0-setup.exe`.
- **Workflow.** `.github/workflows/build.yml` has two jobs. `check` runs on
  every push and pull request (type-check, unit tests, bundle, stealth guard in
  PowerShell). `installer` needs `check` and runs on a `v*` tag or a manual
  run: it refuses a tag that does not match the version, builds the installer,
  uploads it as an artifact and, for a tag, publishes the GitHub release.
- **Docs.** `CHANGELOG.md` is new. `README.md` lists the new features, says
  that nothing is sent anywhere else, and explains how to install a newer
  version by hand. `SECURITY.md` covers attachments and meeting detection.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 143 pass, 0 fail |
| Smoke tests | 207 pass, 0 fail |
| Bundle | pass |
| Stealth guard | pass (6 markers, no updater, no native dialogs, fonts bundled) |

Not done here: building the installer. It needs Windows, so it comes from the
workflow (Actions → Build → Run workflow), and the installed app still has to
pass the functional pass and the stealth checklist before `v4.0.0` is tagged.

## Version 4.1.0

Branch `arena/59d24671-cloakiq`, base commit `d36a74b` (the merge of the 4.0.0
branch into `main`). The app version was 4.0.0.

- **Click-through, small windows, taskbar** (`db6df9e`, 28 files). The overlay
  takes the mouse only where the pointer is over something; Settings and every
  control in the overlay are outside the window's drag area; the bottom bar
  wraps instead of cutting controls off; the window is created as a tool
  window and kept off the taskbar.
- **Opacity slider in Settings.** The track is white at 18% for the dark
  bottom bar and is invisible on the light Settings card. `.range-light` in
  `styles/global.css` draws a grey track, a filled part up to the thumb
  (`--range-fill`, set from the value) and a thumb with a white ring.
- **Fastest model, checked and fixed.** The timing now covers every model
  (`MAX_MODELS` was 8; OpenRouter lists 16), drops the stored time of a model
  that is tested and does not answer while its siblings do, dates every
  measurement (`settings.modelSpeedAt`), can be stopped, and enforces its
  eight-second timeout even for NVIDIA and Anthropic, which are called through
  the main process and ignore the signal. Settings uses a provider's fastest
  measured model when the provider is switched on; the wizard's *Save &
  Continue* waits for the timing in flight.
- **Stand-ins use their fastest model.** `standInModel` in `lib/ai/index.ts`
  replaces "first listed model" for a provider that answers in place of the
  chosen one: the fastest standard-quality model with a measurement from the
  last seven days, otherwise the first listed model. A request with a
  screenshot keeps the first listed model. The failover rule itself is
  unchanged.
- **Opt-in benchmark.** `benchmarkAllProviders` in `lib/modelTiming.ts` times
  every model of every provider with a key that is not switched off, twice,
  keeps the faster reply, and makes the fastest standard-quality model the
  default provider and model (`modelChosen` is cleared for it). A stopped run
  stores what it measured and leaves the default alone. *Settings → API Keys →
  Fastest model* has the button, the progress line with Stop, the result and
  the ranking with a **Use** button per row.
- **Tests.** `tests/ai/measure.test.ts` and `tests/modelTiming.test.ts` are
  new; `tests/ai/speed.test.ts` and `tests/ai/order.test.ts` cover the fresh
  measurements, the ranking and the stand-in model; the smoke suite drives the
  benchmark end to end against the stubbed network (a stopped run, then a full
  run that makes Groq's 20B the default while the faster lite model stays
  unchosen).
- **Version and docs.** `package.json` and `package-lock.json` are at 4.1.0.
  `CHANGELOG.md` has the 4.1.0 entry. `README.md` lists the new test and the
  branch build.
- **Branch build.** `.github/workflows/branch-build.yml` builds the Windows
  installer on a push to this branch (or by hand on any branch) and uploads it
  as the artifact `cloakiq-windows-installer`. It publishes nothing. The first
  run (push of `f8263ea`, run 50804841089) passed both jobs on `windows-latest`
  and produced the artifact, 91,402,162 bytes. The installer itself was not
  downloaded or installed here.
- **Evaluations.** `docs/evaluation-rust-desktop.md` and
  `docs/evaluation-rust-android.md` weigh a Rust rewrite of the Windows app and
  an Android version. Both are reports only; nothing was implemented. (The
  Android report was removed on 21 December 2026, when the Rust work started.)

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 182 pass, 0 fail |
| Smoke tests | 226 pass, 0 fail |
| Bundle | pass |
| Stealth guard | pass |

Not verified in the sandbox (no Windows, no display, no Electron binary): how
the opacity slider looks on a real screen, the real times the benchmark
measures against the providers, and the installer itself, which comes from the
branch build workflow.

## The question detector rewrite

`src/lib/questionDetector.ts` was rewritten and the live flow around it
changed (commit `ab128a2`). Nothing about the app's look changed.

- **Detector.** It scores every sentence and clause on its own instead of
  matching the whole utterance: WH inversion and subject questions, yes/no
  inversion, interview prompts, coding tasks, short questions, Hinglish and
  eleven other languages plus Turkish and CJK, question marks and real tag
  questions. Acknowledgements, small talk and call logistics never count, and
  a statement that only contains a question word does not either. It also
  says whether a question reads as finished.
- **Live flow** (`src/pages/Home.tsx`). The detector is told what the caller
  knows: for 30 s after an answer a short phrase is a follow-up, the first
  20 s of a call accept only a clear question or a task, and words the speech
  engine doubts are not answered unless the question is unmistakable. A
  finished question is answered 0.2 s after the engine's end-of-speech (0.4 s
  before); a fragment waits, is not answered from the idle timer, and is held
  when the engine reports that the speaker has started again.
- **Audio hook** (`src/hooks/useInterviewAudio.ts`). It now exposes the
  engine's average word confidence and its `SpeechStarted` event. Word timings
  were not exposed: nothing uses them yet.
- **Detector log** (`src/lib/detectorLog.ts`, `tests/detectorLog.test.ts`).
  Opt-in under *Settings → More → Question detection*: the last 200 verdicts
  stay in `localStorage`, with the reason and whether Ctrl+0 followed.
- **Checks.** `tests/questionDetector.test.ts` was rewritten for the new
  reasons (9 tests over 160 question and non-question rows, the context rules
  and completeness). The smoke suite gained the unfinished-question,
  speech-started, doubtful-words and detector-log cases.

| Check | Result |
| --- | --- |
| Type-check | pass |
| Unit tests | 191 pass, 0 fail |
| Smoke tests | 237 pass, 0 fail |
| Bundle | pass |
| Stealth guard | pass |

Not verified in the sandbox: how the detector behaves on a real interview.
That is what the detector log is for.

## The Rust workspace, milestone 0

`rust/` holds the first five crates of the Rust build and the CI that builds
them (commits `5b76ac2` and `0f3cddb`). Nothing in it ships; the installed
app is still the Electron one.

- **Crates.** `cloakiq-core` (16 kHz linear16 framing, the live turn timing as
  a pollable state machine, the detector contract), `cloakiq-audio` (the
  Deepgram stream's parameters and URL), `cloakiq-win` (capture exclusion with
  the policy of `electron/stealth.ts`; the `user32.dll` calls are Windows
  only), `cloakiq-cli` (`cloakiq info|version|help`) and `cloakiq-app` (a
  placeholder until the toolkit is chosen). No external dependencies.
- **Version.** `scripts/check-rust-version.mjs` fails when `rust/Cargo.toml`
  and `package.json` disagree; it runs in `npm run check` and in `rust-check`.
- **CI.** Both workflows gained `rust-check` (version parity, `cargo fmt
  --check`, `cargo clippy -D warnings`, `cargo test`) and `rust-installer`,
  which uploads a portable zip of `cloakiq.exe` as
  `cloakiq-windows-installer-rust`.
- **Runs.** The first run, of `5b76ac2` (50834206800), failed `rust-check` at
  the format step. The workspace was formatted, an unneeded `mut` removed and
  the lock file committed; the run of `0f3cddb` (50835787699) passed all four
  jobs. The Rust artifact was 75,339 bytes; it was not downloaded or run here.
- **How it was checked here.** Rust 1.99.0 (release commit `b940084d7`) from
  the `@toolchain-bin` npm packages, run as an unprivileged user on a copy in
  `/tmp`: format clean, clippy clean, 36 tests pass. The Windows-only module
  was type-checked and linted with its `cfg` lifted; it has been linked
  against `user32.dll` on the CI runner only.
- **Not done yet.** Audio capture and the socket, the provider clients, the
  store, the interface and an installer.

## The question detector in Rust, milestone 1

`rust/crates/cloakiq-core/src/detector.rs` is the port of
`src/lib/questionDetector.ts`, with its word lists in `detector_data.rs`.

- **Checked against the TypeScript detector.** `scripts/gen-detector-fixture.mjs`
  runs the TypeScript detector over 13,834 sentences in five contexts and
  writes 18,446 verdicts to
  `rust/crates/cloakiq-core/tests/fixtures/detector-parity.jsonl`. The Rust
  test `the_two_detectors_decide_alike` compares every one of them: question
  or not, confidence, reason and completeness.
- **How it was checked here.** On the same unprivileged copy in `/tmp`:
  format clean, clippy clean, all tests pass, including the parity test.
- **Smaller and quicker to scan.** The lists are indexed by first word, so a
  clause is compared with a handful of phrases instead of about two thousand.

Still not done: audio capture and the socket, the provider clients, the store,
the interface and an installer. The roadmap is in `rust/README.md`.

## Decisions, About and release text

The three questions left open by the Rust workspace were answered on
21 December 2026.

- **Each app stands alone.** The Rust app is to have every feature and its own
  store; a user who installs only the Rust app, or only the Electron app, gets
  the whole product either way. For a user who installs both, the Rust app
  imports the Electron app's store on its first run (read-only, and only if it
  is there) and has an *Import from the Electron app* action for later changes.
  The two apps never write the same file. Recorded in `rust/README.md`.
- **The Android report is removed.** `docs/evaluation-rust-android.md` is
  deleted. The `docs/` folder as a whole is to be removed from the repository
  once the Rust app is finished; `docs/evaluation-rust-desktop.md` stays until
  then.
- **The interface toolkit is Slint**, with the AboutSlint notice in the About
  screen, as the user chose on 21 December 2026. iced is not used.
- **About.** README and *Settings → More* now carry a short description of the
  app and the topics it helps with.
- **Release text.** A draft for the 4.1.0 release (the changes from 4.0.0 and
  the Rust availability) was written for the release page. It is a draft: the
  Rust build is a skeleton, so the Rust paragraph can only be published when
  the Rust app ships, and the speed and memory claims are not measured yet.

## The first interface, and the engine's core (milestone 2, in progress)

The Slint shell and the parts of the engine that have no interface and no
platform are written.

- **The interface crate.** `rust/crates/cloakiq-app` is a Slint 1.19.1 window
  (700×600, always on top, no frame) with a status line, the AboutSlint notice
  and a tray icon. `cloakiq-app --selftest` applies capture exclusion to the
  real window, reads it back and prints the result; the `rust-check` CI job
  runs it on Windows and publishes what it printed as an annotation. Commits
  `53ea71b` to `8255859`; the run of `8255859` (50855947140) was green in all
  four jobs.
- **The engine's core.** `cloakiq-core` gained the prompts (`prompts.rs`,
  `prompts_data.rs`), the settings store and its import of the Electron store
  (`store.rs`, `crypto.rs`), the notes (`notes.rs`), the transcript export
  (`export.rs`), the model catalog (`catalog.rs`), the shortcuts
  (`shortcuts.rs`), the languages (`languages.rs`), a small regular-expression
  engine for the personal-question patterns (`regex.rs`) and JavaScript's
  string rules (`text.rs`). None of it has an external dependency.
- **The AI rules.** `cloakiq-core/src/ai.rs` is the port of `src/lib/ai/`
  (`index.ts`, `health.ts`, `speed.ts` and the constants of `measure.ts`):
  the order providers are tried in, the model a stand-in answers with, the
  memory of providers that failed with 401, 403 or 404, and the measured
  speeds with their bands and labels. The network clients are not written
  yet.
- **Checked against the TypeScript.** `scripts/gen-ai-fixture.mjs` runs the
  TypeScript over 30 scenarios of keys, measurements and remembered failures
  for every provider, with and without a screenshot and with auto-switch on
  and off, and writes 2,906 records to `tests/fixtures/ai-parity.jsonl`;
  `tests/ai_parity.rs` compares every order, stand-in, band, label, grouping
  and health step. `scripts/gen-prompts-fixture.mjs` runs
  `src/lib/prompts.ts`, `notes.ts` and `export.ts` over 15 sessions, 1,121
  questions and 12 transcripts and writes 1,666 records to
  `tests/fixtures/prompts-parity.jsonl`; `tests/prompts_parity.rs` compares
  every prompt, note and transcript byte for byte.
  `scripts/gen-store-fixture.mjs` writes 54 files the way `conf` 10.2.0
  encrypts them, with initialisation vectors that cover every way sixteen
  random bytes can be read as text; `tests/store_parity.rs` reads each back.
- **What the fixtures caught.** Six prompt templates were missing the blank
  line between the context and the question, and the notes prompt was missing
  four; a timestamp constant in the export tests was a month off (3 November,
  not 3 December). All fixed before the commit. The regular-expression engine
  had not been consuming `{n,m}` quantifiers, which its own tests caught. The
  AI fixture cut a message in the middle of an emoji, and the JSON reader
  refused the half of a surrogate pair that JavaScript accepts; the reader
  now puts the replacement character in its place. The rules themselves
  matched on the first run of the fixture.
- **How it was checked here.** On the unprivileged copy in `/tmp`: format
  clean, clippy clean, 126 core tests, the detector parity test, 2 prompts
  parity tests, 3 store parity tests and 2 AI parity tests pass. The AI
  parity test was tried against a fixture with three records altered and
  reported each one with its line number. `cloakiq-core` is built with
  `opt-level = 1` in debug builds, so the hashing in the store test does not
  dominate the run (36 s down to 4 s).
- **Not done yet.** The AI provider clients (the requests and the answers;
  the fallback and health rules are written), audio capture and the Deepgram
  socket, screen capture, the global hotkeys, the screens of the interface
  and an installer.

## The AI provider clients, the fallback chain and the hedge (milestone 2, in progress)

The seven provider clients and the chain that asks them are written, on top
of the rules that choose the order.

- **The clients.** `cloakiq-core/src/provider.rs` is the port of the seven
  classes in `src/lib/ai/`: Gemini, Groq, OpenAI, OpenRouter, Grok, NVIDIA
  and Anthropic. Each builds the request its API takes (the URL, the headers
  and the body, in the same key order), reads a streamed answer line by line
  — keeping a line and a character that arrive in two pieces — or a whole
  answer for the two providers that do not stream, and turns a refusal into
  the message the app shows. The two that the Electron app calls through its
  main process are called here like the others, with the address and headers
  that proxy uses. Nothing in the file touches the network: a request goes
  out and an answer comes back through the `Http` trait.
- **The chain.** `chain.rs` is `streamWithFallback`: the chosen provider
  first, then the next configured one when it cannot answer. Two things are
  never retried elsewhere: a failure after text has been shown, and an answer
  the user stopped.
- **The hedge.** `hedge.rs` is `streamWithHedge`: a second, identical request
  when the first has shown nothing after three seconds, to the next provider
  that can take it (never one that cannot see a screenshot), or to the same
  provider when nothing else qualifies. Whichever produces a token first is
  shown; the other is stopped at that moment. A failure is not hedged. The
  two requests run on two threads; 15 tests script both requests with gates
  that are opened in a fixed order, so each race has one possible outcome.
- **Checked against the TypeScript.**
  `scripts/gen-ai-stream-fixture.mjs` lets the real `streamWithFallback` run
  against a stubbed `fetch` and a stubbed Electron proxy and writes what was
  sent, what came back and what the caller saw for 464 scenarios (80 Groq,
  102 Gemini, 65 OpenRouter, 51 NVIDIA, 57 OpenAI, 52 Anthropic, 57 Grok):
  every provider answering, with the conversation before the question, with
  a model name that has spaces in it, with 21 kinds of refusal for the five
  that stream (24 for OpenRouter) and 18 for the two that do not, with
  nothing to show, with
  every kind of network failure, with a connection that drops after two
  pieces, and with five kinds of screenshot; Gemini's retry
  without thinking and its daily and per-minute rate limits; Groq's reasoning
  effort; OpenRouter's free-model list and key; and 26 scenarios of the chain
  itself (a quota, a server error, a transport failure, a timeout, a missing
  model, stand-ins, a rerouted screenshot, auto-switch off, remembered
  failures, a stop). `tests/ai_stream_parity.rs` replays every one of them
  through the Rust code and compares the requests, the attempts, the
  switches, the text and the error.
- **What the fixture caught.** The first run of the generator sent the two
  providers that do not stream a streamed body, and threw a transport failure
  for a response that was meant to fail later in the body; both were mistakes
  in the script, not in the TypeScript. The first run of the Rust test then
  failed 2 of 464 records, because the fixture wrote how long ago a provider
  had failed instead of the instant; the script now writes the instant, and
  all 464 match.
- **Tried against altered data.** A `topK` of 41 instead of 40 in the Gemini
  request made the test report 116 records with their line numbers, and one
  changed piece of text in the fixture made it report that record with the
  text it expected and the text it got.
- **How it was checked here.** On the unprivileged copy in `/tmp`: format
  clean, clippy clean, 148 core tests (7 for the clients, 15 for the hedge),
  2 AI parity tests and 2 AI stream parity tests pass.
- **Not done yet.** Audio capture and the Deepgram socket, screen capture,
  the global hotkeys, the screens of the interface and an installer. The
  changelog is not touched: it describes what a user of the Electron app sees,
  and the Rust app is not part of 4.1.0.

## The network transport

The provider clients now have something to send their requests over:
`cloakiq-win/src/http.rs`, on `winhttp.dll`.

- **What it is.** `WinHttp` implements the `Http` trait of `cloakiq-core`.
  It opens one session with Windows' automatic proxy configuration, so a
  corporate proxy is used the way Windows is set up to use it, and the TLS
  versions and the certificate store are the ones Windows itself trusts. No
  third-party crate is involved.
- **Limits.** Each step has its own limit (10 s to find the host, 10 s to
  connect, 30 s to send, 60 s between two pieces) and a request has 60 s in
  all, as in the Electron app. A stop (`Cancel`) ends the wait within 20 ms,
  whether it comes while the first token is awaited or between two pieces.
- **Why a thread per request.** Closing a WinHTTP handle from a second thread
  while Windows is using it is not safe, so the request runs on a thread of
  its own, the only one that touches its handles. The thread that asked for
  the answer waits for the next piece and gives up the moment the request is
  stopped or its time is up; the request then ends by itself, finds nobody
  listening and closes its handles. The session stays open until the last
  request that may still be using it is gone.
- **What it refuses.** A request that was stopped before it went out is not
  sent. A header with a line break, a null or a colon in its name is refused
  before anything is opened. An address that is not HTTP or HTTPS, or whose
  port is not a number a socket can have, is refused. Error text never holds
  an address, a key or a body.
- **Tests.** 12 tests run against a small HTTP server on the loopback
  address: a whole body with its status and reason, a refusal with its status
  and reason, a streamed answer that arrives piece by piece, a stop during a
  read, a stop while waiting for the first token, a stop before the request
  went out, the 60 s limit shortened to 300 ms, a caller that has had enough,
  a server that is not there, a header with a line break, the address parser,
  and the hedge itself: its first request goes to a server that says nothing
  and its second answers, and the first is stopped rather than waited for.
- **What the first Windows run caught.** The real calls compiled and
  clippy was clean on Windows, and 16 of the 19 tests passed. Three failed,
  all of them tests that read an answer the server is still writing: the
  first piece never arrived. The cause is a WinHTTP behaviour the stand-in
  did not have. A read that asks for more than Windows has waits until the
  buffer is full or the answer is over, and the read asked for the whole
  16 KB buffer every time. Each read now asks for exactly what Windows says
  is there (one byte when Windows says there is nothing, so that a read of
  zero bytes still marks the end and a read that fails still reports an
  answer that was cut short). The stand-in was made to wait the way Windows
  does: it reproduces the three failures without the fix and passes with it.
- **How it was checked here.** This machine is not Windows, so the tests
  cannot run against `winhttp.dll`. They were run on the unprivileged copy in
  `/tmp` against a stand-in for the eleven WinHTTP calls (it is not part of
  the repository): 19 tests pass, 7 of them the capture-exclusion tests that
  were already there. Four deliberate mistakes were each caught by the tests
  that cover them: a wait that ignores the stop flag (3 tests fail), a wait
  that ignores the deadline (1), a read that goes on after the caller has had
  enough (1), and a read that asks for the whole buffer (the 3 that failed on
  Windows). Format and clippy are clean on the Windows run in CI. (This
  machine cannot compile the Windows calls: the check that was meant to do
  so was passing no `--cfg windows` to the compiler, as the next section
  explains.)
- **Not done yet.** Audio capture and the Deepgram socket, screen capture,
  the global hotkeys, the DPAPI protector of the store, the screens of the
  interface and an installer.

## The seal of the store

The settings store had a `Protector` trait and a stand-in for it; it now has
the real one, `cloakiq-win/src/dpapi.rs`.

- **What it is.** `Dpapi` implements `Protector` on the two Data Protection
  API calls: what is sealed can be opened by the same signed-in user on the
  same machine and by nobody else. No dialog is ever shown, and no key of
  the app's own is involved, so there is nothing to type in or back up.
- **The extra value.** Every blob is sealed with one fixed extra value, and
  opened with the same one. It is not a secret: it is there so that a blob
  copied out of the store is not opened by another program that merely calls
  the same API for the same user.
- **The wording.** A refusal is shown as a sentence with the Windows code
  at the end, for the errors a user can act on (no key for this user on this
  machine, the user's key could not be used, the data was not sealed by this
  app for this user, out of memory) and as the code alone for the rest.
- **Tests.** Five tests run everywhere: what is sealed is opened again, the
  same extra value goes out both ways, a blob sealed with another value is
  not opened, nothing is asked of Windows for nothing, and a refusal is
  shown in words with its code. Five more run on Windows against the real
  calls: the round trip (the text is not in the blob), two blobs of the same
  text differing, a blob that was changed, a blob sealed with another value,
  and the store itself saved and loaded through Windows.
- **How it was checked here.** On the unprivileged copy in `/tmp`: the five
  tests that run anywhere pass (24 in the crate with the HTTP tests, against
  the stand-in for WinHTTP). Format and clippy are clean on the Windows run
  in CI, which is where the Windows calls are compiled.
- **Not done yet.** Audio capture and the Deepgram socket, screen capture,
  the global hotkeys, the screens of the interface and an installer.

## The speech stream

The interview audio now has a path of its own, from what the computer is
playing to the words on screen. It is in four pieces: two that run anywhere
and are tested here, and two that call Windows.

- **The audio graph** (`cloakiq-core/src/pcm.rs`, `cloakiq-audio/src/pump.rs`).
  `Level` is the gain of 2.6 and the compressor of the Electron app's audio
  graph, with the settings of the Web Audio node: threshold -42 dB, knee
  28 dB, ratio 8, attack 3 ms, release 180 ms, and the make-up gain the node
  applies by itself. It is a simpler circuit (no look-ahead, a peak envelope),
  so it gives the same shape and not the same samples. `Resampler` takes the
  place of the browser resampling the capture to 16 kHz: each output sample
  is the average of the input over the window it covers, so nothing above
  the new Nyquist frequency is folded back into the speech band. `Pump` is
  the three in a row, and its loop reads a capture, sends every frame to a
  session, and ends when it is told to stop, when the capture fails or when
  the session is gone.
- **The session** (`cloakiq-audio`). `transcript` reads the engine's messages
  into segments, partial words and an end-of-speech count, with the limits of
  the hook (400 segments; tags and control characters stripped). `session` is
  the conversation: the frames and the keepalives, the Finalize message and
  its 500 ms, the language change that reopens the stream without resetting
  the transcript, the reconnect with its backoff (3 s doubling to 30 s, six
  attempts), the 12 s silence warning, and audio that is dropped while there
  is no connection and held while one is being opened. It is written against
  two traits (`Connector`, `Socket`), so all of it is tested with a scripted
  socket and no network.
- **The capture** (`cloakiq-win/src/audio.rs`). `Loopback::open` captures the
  default playback device with WASAPI loopback, which is what
  `getDisplayMedia` gives the Electron app. The format is read from the
  device's own description and its mix is taken as it is: 32-bit float or
  16/32-bit PCM, at any rate and with any number of channels, mixed to mono.
  A packet the device marks as silent is silence whatever its bytes hold.
  The device is asked to signal when audio is there, and polled when it does
  not. The calls are compiled on Windows only; reading a format is plain data
  and is tested anywhere.
- **The socket** (`cloakiq-win/src/socket.rs`). `WinHttpConnector` opens the
  stream on `winhttp.dll` and passes the key the way the Electron app does,
  as the sub-protocol `token, <key>`: a browser cannot set headers on a
  WebSocket. `WinHttpSocket` is the `Socket` the session talks through.
- **Why the socket has two threads.** WinHTTP's WebSocket has no receive
  timeout. A receive waits for the server for as long as it is silent, which
  is most of the time, and a send waits when the connection has stalled. A
  reader thread and a writer thread do all the talking to Windows; the
  session thread hands messages over and waits for them with the timeout it
  was given, so a stalled connection cannot hold up the app. A message that
  arrives in pieces is put together until its last part comes.
- **How closing works.** Windows allows one send and one receive at the same
  time on a socket, but a handle may not be closed while either is in
  progress, and a receive that is waiting cannot be cancelled. Closing
  therefore sends a close frame (on the send side, which is allowed during a
  receive), and the server's answer ends the receive that was waiting. Only
  then is the handle closed. A server that does not answer is given up on
  after three seconds: whoever is still in a Windows call keeps the handles
  and closes them when that call returns. What has not gone out by then is
  not sent.
- **What is refused.** An address that is not `ws` or `wss`; a key that is
  not a token a browser would accept; a server that answers the upgrade with
  anything but 101. A send that would leave more than a megabyte waiting
  (about half a minute of audio) fails rather than growing: the session
  treats that as a lost connection and reconnects.
- **Tests.** 34 tests in `cloakiq-audio` (the URL, the transcript, the
  session, the pump) and 17 in `pcm`. 15 more in `cloakiq-win` run against a
  small WebSocket server on the loopback address, which does its own SHA-1
  and framing: the handshake and what Windows sends in it, text and binary
  both ways, a message in several frames, a message larger than one read, the
  server closing, closing while a receive is waiting, a server that does not
  answer the close, a server that refuses the upgrade, one that never
  answers, no server at all, sending to a server that reads nothing, and the
  speech session itself running on the socket. Seven more check the capture's
  formats, and one runs on Windows against the real device when the machine
  has one.
- **A mistake found on the way.** `WinHttpOpenRequest` was being called with
  seven arguments; it takes eight, the last being the context value. The
  tests could not show it, because the stand-in for WinHTTP had the same
  signature. It is fixed, and the stand-in now takes the eighth argument too.
- **What the first Windows run caught.** It did not get as far as a test:
  the crate did not compile. Six errors, all in code that only Windows
  builds: a vtable read as a pointer to the table instead of the table, two
  values declared inside a block and used after it, an associated function
  called without its type, the new module's `WinHttpOpenRequest` missing
  its eighth argument, and two clippy lints. None of it had been caught
  here, because the check that was meant to compile the Windows-only code on
  this machine was not doing so: the wrapper that runs the toolchain clears
  the environment, `RUSTFLAGS` with it, so `--cfg windows` never reached
  the compiler. The wrapper now passes it through, the compiler is told to
  accept the flag, and a deliberate mistake in Windows-only code was put in
  to confirm that the check fails on it.
- **How it was checked here.** On the unprivileged copy in `/tmp`: format
  clean, clippy clean with the Windows calls compiled in, 220 tests in the
  workspace, and 46 in `cloakiq-win` with the stand-in for WinHTTP. Three
  deliberate mistakes were each caught by the tests that cover them: pieces
  of a message not put together (2 tests fail), closing without telling the
  server (4), and closing without waiting for the reader (1). The stand-in
  ends the process if a handle is ever closed while a call is in progress;
  it never did.
- **The Windows run.** After the compile errors above were fixed, the run
  on Windows is green: format, clippy and 52 tests in `cloakiq-win`. All 15
  socket tests pass against the real `winhttp.dll`, the loopback capture
  opens or reports that the machine has no playback device, and the five
  DPAPI tests run against the real Data Protection API.
- **Not done yet.** Screen capture, the global hotkeys, the screens of the
  interface and an installer.

## Screen capture, hotkeys, meeting detection and key tests (milestone 2, finished)

The last pieces of the engine that have no interface: what the app sees,
what it is told, and how it learns that a key works. With them the engine
of Milestone 2 is complete, and the screens of the interface come next.

- **The screenshot** (`cloakiq-core/src/image.rs`, `cloakiq-win/src/screen.rs`).
  `screen.rs` copies the display nearest the cursor with GDI, which is the
  display `desktopCapturer` picks in the Electron app, and `image.rs` makes
  of it what the AI gets: at most 1600 pixels wide, JPEG at quality 82, as a
  `data:image/jpeg;base64,` URL. The scaling is a separable triangle-weighted
  average, so a thin line is not lost between samples. The encoder is checked
  against Pillow, which is not a dependency of the project: on a screen-like
  picture the two are on par (mean error 1.8 against 3.4 at 64×48, 2.1
  against 2.5 at 160×90). `jpeg_size` reads the size back out of the bytes,
  which is how the tests know what was encoded. The app's own window is not
  in the picture: the capture exclusion leaves it out, as it does for the
  Electron app.
- **The global hotkeys** (`cloakiq-win/src/hotkeys.rs`). Nineteen keys, in
  the order the Electron app registers them: the eight actions, the three
  older aliases, and the eight that move and resize the window. Windows
  gives a hot key to the thread that registered it and to no window, so a
  thread of their own registers them and listens. A key another program
  holds is left out and named in the report, which is what the settings
  screen shows; the rest are registered all the same. Holding a key down
  counts once (`MOD_NOREPEAT`), as in Electron. What the plan is, and which
  keys fail and why (not an accelerator, a duplicate of an earlier key, or
  Windows refusing with its code), is plain data and tested anywhere; the
  thread, the loop and the real calls are tested on Windows.
- **Meeting detection** (`cloakiq-core/src/meetings.rs`,
  `cloakiq-win/src/tasklist.rs`). The port of `electron/meetingDetect.ts`:
  the eight rules, the reading of `tasklist /FO CSV /V /NH`, and a detector
  that polls every five seconds and reports only changes. A listing runs on
  a thread of its own and has four seconds, so one that hangs cannot hold
  up the caller, and polls never overlap.
  `scripts/gen-meetings-fixture.mjs` writes 108 records (the rules, 23
  listings and 84 sets of rows, in which 272 apps are found), and
  `tests/meetings_parity.rs` compares every one. `tasklist.rs` runs the
  program with no console window (`CREATE_NO_WINDOW`), reads at most 8 MiB
  and stops it after four seconds, as the Electron app's `execFile` options
  do. The regular-expression engine gained `\W`, `\D` and `\S`, which the
  Teams rule needs for `[\s\S]`.
- **Key tests** (`cloakiq-core/src/keys.rs`). The port of `testApiKey` in
  `src/pages/ApiSetupPage.tsx`: what each of the eight keys is tried with
  (a one-token answer, a listing of models, or a second of silence for the
  speech key), what the user is told, and how long the test may take (10 s,
  15 s for NVIDIA, 30 s for Anthropic). The two keys the Electron app tries
  through its main process are tried directly. A request body is bytes now
  (`HttpRequest.body`), because the speech key is tried with a sound file.
  `scripts/gen-keys-fixture.mjs` takes the function from the page as it
  stands, runs it against a network that is replaced, and writes 322
  records; `tests/keys_parity.rs` compares every request (method, address,
  headers, body) and every answer.
- **What the fixtures caught.** The keys fixture showed that the page's
  `message` is not always text: a provider whose error message is a number
  gets a number back, which the Rust shows as text. It also pins the
  25-character rule of the Gemini message to JavaScript's way of counting
  (an emoji is two), which the Rust does with `text::utf16_len`. The
  meeting rules and the listing reader matched on the first run.
- **The fixture checks run in CI.** `npm run check:fixtures` runs the
  `--check` of all seven fixture scripts, and the `check` job of both
  workflows runs it, so a fixture that no longer matches its TypeScript
  fails the build instead of checking nothing.
- **Mistakes on the way.** A local variable was given the name of the
  function it was called from (`rules`, `listing`, `frame`), three times,
  which does not compile. `Hotkeys::update` handed an `Arc` of the handler
  to a parameter that wants a closure; it calls the constructor that takes
  the `Arc`. A test expected a rebound action to lose its key to the fixed
  key that shares it; actions are registered first, so the fixed key is the
  one left out. And a patch made only to the scratch copy in `/tmp` (the
  `std::os::windows` call, which cannot be compiled on Linux even with
  `--cfg windows`) was copied back to the repository by the step that
  brings formatted files back, because the scratch copy had not been
  re-synchronised first: `tasklist` lost its `CREATE_NO_WINDOW` flag for a
  while. It is restored, and the scratch copy is now synchronised before
  every format.
- **How it was checked here.** On the unprivileged copy in `/tmp`: format
  clean, clippy clean (also with the Windows calls compiled in, by passing
  `--cfg windows`; the one call that needs a Windows standard library is
  left out of that run and compiled by CI), 201 tests in `cloakiq-core`,
  2 + 2 + 1 + 2 + 4 + 2 + 3 parity tests, 34 in `cloakiq-audio` and 35 in
  `cloakiq-win`. The GDI capture, the hotkey thread, `tasklist` itself and
  a GET with no body are tested on Windows, by the `rust-check` job.
- **Not done yet.** The screens of the interface and an installer.

## The app without its window (milestone 3, in progress)

Milestone 2 delivered the engine: every part of the app that has no
interface. What was missing was the thing that holds the parts together and
decides what the user sees. That is the new crate `cloakiq-flow`, and it is
written so that it can be tested without Windows and without a window.

- **One state, one lock.** `state.rs` holds everything the interface draws
  (the screen, the settings, the pages of answers, the chat, the live line,
  the transcript, the meeting prompt, the notes, the detector log). The
  workers change it and the interface reads it. `app.rs` is the handle every
  caller holds: the interface calls it from the window's thread, the
  shortcuts from theirs, and it hands everything that waits (a provider, the
  speech engine, a process listing) to a thread of its own.
- **The machine is a trait.** The network, the speech socket, the seal of the
  store, the folders, the screenshot, the capture of the sound card, the
  clock and the registration of shortcuts are one trait, `Platform`. The app
  is written against it; `cloakiq-app` will be the one place that calls
  Windows.
- **Answers** (`answers.rs`) follow `src/pages/Home.tsx`: one request writes
  into one page, a newer request takes over from the one before it, live and
  screen answers may be hedged while chat and follow-ups never are, the last
  four exchanges go with every request, 600 / 1400 / 700 / 2048 tokens for
  live / screen / follow-up / chat, and an answer nobody asked for takes the
  view only when the user is on the newest page and has not touched anything
  for two seconds.
- **The live turn** (`live.rs`) is the React effect of the Electron app as a
  loop: it watches what the speech engine says, feeds the `TurnTracker` of
  the core, shows a question on a page of its own while it is still being
  formed, and asks for the answer when it is due. A dropped connection takes
  that page down, as it does in the Electron app.
- **The rest.** `meetings.rs` turns the meeting detector's changes into the
  prompt (or straight into listening, when the user chose that).
  `persist.rs` reads and writes the store and imports the Electron app's file
  without ever writing it. `format.rs` turns what a model wrote into the
  blocks the interface draws.
- **How it was checked here.** `tests/flow.rs` drives the app the way the
  interface and the shortcuts do, on a machine made of test doubles: a
  scripted network, a scripted speech engine, a fake sound card, a fake
  screen and a temporary folder. Fifteen tests cover a question that was
  heard and answered, a screenshot, a newer answer taking over, a failure,
  the chat, the call saved with its notes and reloaded from the store, the
  transcript export, a key test, a rebound shortcut, the import of the
  Electron store, the meeting prompt, and automatic answers switched off.
  Eleven more test the state and the formatting. Format and clippy are clean
  on the unprivileged copy in `/tmp`.
- **Not done yet.** The screens in Slint, the Windows implementation of the
  platform, and an installer.

## The resume reader and chat attachments (milestone 4, finished)

Milestone 3 is finished: `85213de` drew every screen in Slint and wired it to
`cloakiq-flow`, and CI built it. Milestone 4 gives the Rust app what the
Electron app has and it has not. The first two features are the resume reader
and the files attached to a chat message. The Electron files are the
specification (`src/lib/resume/*`, `src/lib/attachments.ts`); they have no
unit tests, so the fixture was written from them.

- **What a model answers becomes a profile** (`resume/parse.rs`). A tolerant
  JSON reader for answers that are fenced, wrapped in prose, written with
  smart or single quotes, cut off or holding an unescaped quote; the aliases
  of each key; the clean-up and the limit of each field; the two profile URLs;
  the merging of an import into the form, which never overwrites what the user
  typed; and the redaction of a provider's text before it is shown.
- **The file's own text** (`resume/text.rs`). Which kind of file a name and
  its first bytes stand for; the decoding of UTF-8, UTF-16 and Windows-1252
  text; the clean-up of what a reader extracted; the test for text that can be
  read; and the 30,000 character cap.
- **The prompts and the provider planning** (`resume/prompt.rs`,
  `resume/analyze.rs`). The three prompts, word for word. The choice of
  provider, a time limit and a stop flag for each model call, the
  page-by-page transcription of a scan, and one retry when the answer is
  unusable. A failure is told apart from the provider's own message only, so
  the hint to add a second API key is no longer shown for every failure when
  one provider is configured.
- **Chat attachments** (`attachments.rs`). The size in words, the 12,000
  character cap that cuts at a word, and the blocks a file adds to a prompt.
- **The regular expressions** (`regex.rs`) gained `find_all`, `replace_all`
  and `split`.
- **Checked against the TypeScript.** `scripts/gen-resume-fixture.mjs`
  bundles the TypeScript with esbuild and writes 1,428 records of 23 kinds to
  `rust/crates/cloakiq-core/tests/fixtures/resume-parity.jsonl`;
  `tests/resume_parity.rs` checks the Rust against every one of them. The
  script joins `npm run check:fixtures`.
- **Node 20 and windows-1252.** The first CI run of this work
  (run 51023653116, commit `c1b5fe2`) failed at `npm run check:fixtures`: the
  Rust job passed, and the fixture was out of date under the runner's Node 20.
  Node 20 decodes the label `windows-1252` as Latin-1, so a smart quote comes
  out as the invisible U+0093, where Chromium (and Node 22) give U+201C. The
  generator now applies the Encoding Standard's table itself, which is what
  the Electron app has, and the fixture is the same on Node 20.20.2 and
  Node 22.22.3. The fixture file did not change.

| Check | Result |
| --- | --- |
| `cargo test --workspace` | pass (the core's 247 unit tests and 10 resume parity tests among them) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo fmt --all --check` | clean |
| `npm run check:fixtures` | nine fixtures up to date, on Node 20.20.2 and Node 22.22.3 |

- **The formats themselves, then the card and the button.** DOCX came in
  `5c8ec5b`, the PDF reader with its fonts, content stream and text layers
  in `47513f2` (13 of 13 records against the fixture), and the images in
  `239816c`: JPEG, PNG, WebP with the vendored `image-webp`, and the CCITT
  fax decoder, checked pixel for pixel against ImageMagick. The engine side
  of the card and the button followed in `cdc96c1` — an import can be
  cancelled and run again, with the Cancel and Try again of the Electron
  card — and `73706cd`: a file read on the device, three at most, sent
  with the message, folded into the prompt, an image sent as the
  screenshot, the chips on the message and the list cleared at send.
  `2c0d32e` drew all of it in Slint — the card with its locked, idle,
  working, done and error states and the Undo and Remove behind them, the
  Attach pill beside the chat input with its removable chips, and the file
  list itself, which is a sheet over the window and never a native dialog,
  because the stealth guard says the app shows no native windows. Its run
  (51263912870) failed at the Rust lints on a borrow mistake; the fix
  `254f1c1` then ran green in every job (51267159700).

## The two executables and the close of the port (milestone 5)

Milestone 4 is finished and this milestone is the packaging it was waiting
for: the roadmap's milestone 5, *the `.exe` artifacts of both apps and the
release*.

- **Both apps build an artifact on every push.** The branch workflow's
  Rust job no longer waits for a manual run: it builds the workspace in
  release and uploads `CloakIQ-<version>-rust-win-x64.zip` with
  `cloakiq-app.exe` and `cloakiq.exe` side by side and the README, next to
  the Electron installer the same push already produced.
- **A tag publishes both.** In the release workflow the Rust job runs for
  a tag as well, after the Electron installer, and adds the zip to the
  release the installer made — so `v4.1.0` will carry a `setup.exe` and a
  Rust zip. A manual run uploads the zip and publishes nothing, as before.
- **The report goes.** `docs/evaluation-rust-desktop.md` is deleted with
  the `docs/` folder, which the decision of 21 December 2026 kept for
  exactly as long as the Rust app was unfinished.
- **A failure at start says why.** The windowed build has no console, so
  a start-up error used to close the process without a word. Every run
  writes `%APPDATA%\CloakIQ\startup.log` — the version and renderer
  backend it started with, each step that passed, and the message of the
  step that failed or panicked — and the next start writes it again.
- **The version and the changelog.** `package.json` and the workspace
  `Cargo.toml` are both at 4.1.0 and `check-rust-version.mjs` keeps them
  so. The changelog's Unreleased section now carries the Rust app and the
  resume import, which had gone unwritten while the feature itself was
  finished.

- **The first run on a real machine, and what it found.** The startup
  log earned its keep at once: on the tester's machine the app could not
  make an OpenGL context, so it now starts again with Slint's software
  renderer when that happens and double-click opens the interface.
  Settings, which was wired only into the interview screen, now replaces
  the screen it was opened from everywhere. The palette and radii were
  aligned with `src/lib/theme.ts`: the lime accent instead of orange,
  the Electron app's greys, 16px cards, the 20px window radius and its
  font. The setup screens are still dark where the Electron app's are
  light; that is the next pass.
- **The tester's screenshots, and the fixes they called for.** The window
  could be left with a taskbar button and as a black box in a screenshot:
  the tool-window style had been set once, without the frame change the
  shell needs to re-read it. It is now set before every show and checked
  every second, it is read back, and the startup log says when the window
  was dressed; Hide still puts the window away entirely. The screens
  around the call were rebuilt from the photographs: compact history
  rows and a transcript that separates interviewer, you and the answers,
  a file picker that opens in Downloads with the usual folders and the
  drives at its top and lists only readable files, shortcuts recorded
  from the keyboard instead of typed, the Electron-import button gone
  from Settings (the first run already read that store), the CloakIQ
  logo in the header, and the home and setup screens tightened so nothing
  floats in dead space.
- **Black windows and unreadable PDFs, from the next round of
  photographs.** The window could come up as a black rectangle: the
  frame change the taskbar style needs had been attached to every style
  write, including the focus style around every show, and Windows can
  leave a blank composited frame after that and after the display
  affinity changes. The frame change now belongs to the taskbar style
  alone (and is skipped when the style already stands), dressing happens
  only on the event loop, and the paint timer asks for fresh frames just
  after dressing and just after the window reappears. The PDF reader had
  a worse, quieter fault: a cross-reference *stream* was read without
  stepping over its `num gen obj` header, so it never yielded a stream
  at all, and type-2 entries were resolved with the object-stream
  *number* as if it were a byte *offset* — every xref-stream and hybrid
  PDF (the current producers' default) was refused as damaged. Both are
  fixed and pinned by two generated test PDFs; hybrid `/XRefStm`
  sections merge over the table's free placeholders. The picker now
  retries a momentarily locked file, follows folder links as folders,
  and writes the failing path and reason to the startup log, as it does
  for a resume import that fails.
- **An installer for the Rust build.** The portable zip was invisible to
  Windows — not under Settings → Apps, not in the Start menu — because a
  zip registers nothing. `rust/installer/cloakiq-rust.iss` (Inno Setup, built
  by both workflows beside the zip) installs per-user with a Start-menu
  shortcut, the app's icon and a real uninstaller entry, so the Rust app
  shows up in Installed apps like the Electron one does.
- **Gemini keys always came back invalid.** Both apps tried a key by
  asking one model — the fallback in both, and the Electron store's
  default — named `gemini-3.5-flash`, which never existed (the model lists
  already said so). Google's 404 for the missing model was displayed as
  "Invalid Gemini Key", so a brand-new key failed while every other
  provider's test, which asks something real, passed. The Gemini test now
  lists models instead of asking one — the listing needs no model at all —
  in the TypeScript and mirrored in Rust (`keys.rs`: `DEFAULT_MODELS`
  loses its Gemini entry, `GEMINI_MODELS_URL` loses the trailing slash it
  shared with the model name), the keys parity fixture regenerated from
  the page, and `electron/ipc.ts` defaults to and migrates to
  `gemini-3.6-flash`, with `gemini-3.5-flash` joining its dead-model list.
  Gates: rustfmt, workspace tests (536), clippy `-D warnings`; `npm test`
  (192), typecheck, fixtures current.

- **Gemini and NVIDIA keys tested fine but could not answer.** With the
  key test repaired, activating either provider still failed over to
  another provider. Three faults in the answering path: NVIDIA's whole
  list is callable in name only — a live probe on 2026-10-24 shows its
  /v1/models entries answering chat 404 "Function not found for account"
  or not answering at all, while the key test (a models listing) passes —
  so the list is now three IDs that each answered live
  (`openai/gpt-oss-20b`, `z-ai/glm-5.3-flash`,
  `nvidia/nemotron-3.5-lightning-30b-a3b`), mirrored in the Rust catalog.
  Gemini 3.x rejects `thinkingBudget: 0` with a generic 400 that never
  says "thinking", so the retry keyed on that word never fired; the
  thinking config is now per family (`minimal` for 3.6 Flash and 3.1
  Flash-Lite, `low` for 3.8 Flash, which rejects `minimal`) with a
  status-keyed step-down (drop thinking, then drop the sampling
  parameters), and SSE parsing takes every text part while skipping
  thought parts instead of only `parts[0]`. And the chosen provider was
  asked for `settings.activeModel` verbatim, so a retired model saved by
  an older version failed every answer; `primaryModel` (Rust:
  `primary_model`) substitutes the stand-in model when the catalog no
  longer lists the chosen one. Fixtures regenerated — the AI generator's
  label map is now scoped per provider, since `openai/gpt-oss-20b` sits
  on both Groq and NVIDIA. Gates: rustfmt, workspace tests (536),
  clippy `-D warnings`; `npm test` (193), typecheck, fixtures current.

- **Retest of the last build: NVIDIA 410, Gemini 403 — and three new
  providers (Requesty, Cohere, Hugging Face).** NVIDIA's shipped default
  `openai/gpt-oss-20b` was retired 2026-11-18: the catalog swaps it for
  `google/gemma-4-31b-it`, 410 joins the sticky statuses (401/403/404/410)
  in `health.ts`/`ai.rs`, and 402/403/410 now surface the provider's own
  message in notices and key-test results (both apps) — a Gemini 403 is a
  project-level refusal (free-tier verification, billing, leaked key)
  that Google's wording alone distinguishes, and the old Gemini key test
  truncated any message over 25 characters to "Invalid Gemini Key"; the
  full message is shown now. New providers, both apps: **Requesty**
  (`router.requesty.ai/v1`, email signup, no card, 200 free requests/day
  over 12 $0 models; catalog: nemotron-3-ultra-550b, nemotron-3-super-120b,
  nemotron-3.5-lightning-30b, gemma-4-31b-it — a SambaNova-shaped first
  draft was renamed because the maintainer verified SambaNova itself asks
  for a card), **Cohere** (`api.cohere.ai/compatibility/v1`, trial key:
  1,000 calls/month, no card; catalog: command-a-plus-05-2026,
  command-a-03-2025, north-mini-code-1-0), and **Hugging Face**
  (`router.huggingface.co/v1`, OpenAI-compatible; free accounts carry NO
  inference credits — calls 402 until credits are bought, PRO $9/mo
  includes $2 — so it is badged CREDITS and its key test is the models
  listing, which spends nothing; catalog: GLM-5.3-Flash,
  DeepSeek-V4-Flash-0731, Qwen3.8-27B, gpt-oss-120b). AMD Radeon Cloud
  was wired and then removed: the maintainer checked first-hand that it
  does not work. The chain is now gemini, groq, openrouter, nvidia,
  requesty, cohere, huggingface, openai, anthropic, grok; the three new
  ones are text-only v1. Fixture generators updated per provider (the
  stream generator's generic SSE body is not valid for non-streaming
  providers — they take whole-JSON bodies) and the hedge suite's scripted
  routes extended to the new URLs; the vision enumeration test and the
  Gemini full-message unit test updated. Gates: rustfmt, workspace tests
  (536), clippy; `npm test`, typecheck, fixtures current.

- **Retest: "No handler registered" for the new providers, and Gemini/NVIDIA
  still failing — handler nesting fix plus listing-based model discovery.**
  The Requesty/Cohere/Hugging Face `ipcMain.handle` registrations in
  `electron/ipc.ts` sat inside the Anthropic handler's response callback
  (a scripted insertion swallowed Anthropic's closing lines into the next
  blocks), so they registered only after an Anthropic response finished;
  testing Requesty or Cohere first hit Electron's "No handler registered".
  The block is moved after Anthropic's proper close (braces now balance at
  the handler level; typecheck stayed green throughout, which is how it
  shipped) and `tests/ipcHandlers.test.ts` now asserts every handler is
  top-level — verified it flags exactly the four nested registrations in
  the broken commit. For Gemini/NVIDIA: on a 404/410 (model retired or
  never on this account; catalogs are snapshots) the provider now reads
  the account's own models listing (NVIDIA via the existing test-key
  bridge, Gemini via `GET v1beta/models`) and retries once with a stand-in
  — catalog models the account lists first, then the first listed chat
  (NVIDIA, embeddings/rerankers skipped) or Flash (Gemini) model — in both
  apps (`gemini_attempt`/`nvidia` wrappers in Rust, `attempt`/`call` in
  TS). A Gemini 403 is project-level and untouched by design; its message
  is shown. Stream fixtures: listings answered out of band in the
  generator stubs and in `Replay` (600 scenarios, incl. two recovery
  scenarios and the chain scenario whose Gemini 404 now queues the retry
  refusal). Gates: `npm test` (+2 guard tests), typecheck, fixtures
  current; rustfmt, workspace tests (536), clippy.

- **Workflow artifacts would not download — branch builds now also publish
  to a rolling `dev` prerelease.** The artifacts themselves were healthy
  (API: both present, correct sizes, unexpired, created with the run), but
  GitHub serves artifact downloads as a redirect to Azure blob storage
  (`productionresultssa*.blob.core.windows.net`), and that hop fails from
  the maintainer's network — the sandbox's egress hits the same wall
  (allowlisted hosts only), which is also why the files cannot be fetched
  here and re-uploaded by hand. `branch-build.yml` gains a `publish-dev`
  job (needs both installer jobs, `contents: write`, serialized by its own
  concurrency group) that downloads both artifacts in-runner and mirrors
  them onto a rolling prerelease tagged `dev` — assets replaced in place
  (`gh release upload --clobber`), notes naming the commit and run. Release
  assets download from GitHub's CDN instead, at a stable URL. The tagged
  release flow in `build.yml` is unchanged.


- **Reasoning text no longer leaks into answers.** The newly added
  gateway providers (Requesty, Hugging Face, and anything else serving a
  thinking model in OpenAI shape) merge the model's chain-of-thought into
  the reply text as `<think>…</think>` blocks — Nemotron/DeepSeek/GLM/Qwen
  thinking modes do this — and every provider yielded it verbatim. New
  `src/lib/ai/thinkFilter.ts` (`ThinkFilter`/`stripThink`): stateful across
  stream chunks (a tag can be split anywhere), handles
  `think`/`thinking`/`reasoning`/`thought`/`antml:thinking`, case-insensitive,
  attributes allowed; an unclosed block is discarded whole at stream end.
  Wired into all ten providers (streaming: groq, openrouter, openai, grok,
  gemini; whole-body: nvidia, requesty, cohere, huggingface) and mirrored
  exactly in Rust (`ThinkFilter` in `provider.rs`, applied in
  `finish_openai`, `gemini_attempt`, `proxied_openai`, `anthropic`). The
  Anthropic reader also changes from "first block only" to "every text
  block, in order" — an answer opening with a thinking block previously
  read as empty and errored. Unit tests on both sides
  (`tests/ai/thinkFilter.test.ts`, `think_blocks_are_stripped_from_answers`);
  stream parity fixture regenerated (600 scenarios; the two anthropic
  block scenarios changed: thinking-then-text now answers, a typeless
  numeric block now errors in both apps alike).

The release itself — tagging `v4.1.0` and publishing the draft release
text — is left to the maintainer: everything the tag needs is built and
green.


## TinyASR on-device transcription (Rust app)

- `cloakiq-core::tinyasr`: language→pack mapping for 70 languages,
  model paths/status/deletion under the shared data dir, a Hugging
  Face downloader over the existing `Http` trait (gunzip with CRC
  check, atomic `.part` write, cancel), and a translator turning
  recognizer events into the Deepgram-shaped JSON the transcript
  pipeline already consumes.
- `cloakiq-audio`: `Speech::start_tinyasr` runs the vendored TinyASR
  (Apache-2.0, pinned) in-process on the 16 kHz capture stream;
  silence warnings and finalize behave as on the Deepgram path.
- `cloakiq-flow`: engine choice, download state with progress,
  model deletion, and engine-aware `speech_ready` / language routing.
- `cloakiq-app` UI: "Listening" card in setup and Settings — engine
  picker, download button with progress, delete-model button.
- `cloakiq-tinyasr-helper`: the same recognizer as a pipe-driven
  sidecar for the Electron app (length-prefixed s16le in,
  Deepgram-shaped JSON lines out).
- Electron mirror: `electron/tinyasr.ts` downloads the same packs to
  the same folder and drives `cloakiq-tinyasr-helper` over pipes
  (length-prefixed s16le in, Deepgram-shaped JSON lines out);
  `useInterviewAudio` branches between socket and sidecar behind one
  message handler; setup and Settings share `TinyAsrPanel` (engine
  choice, auto-download on choosing TinyASR, delete-model).
