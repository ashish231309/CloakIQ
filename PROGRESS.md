# CloakIQ 4.0.0 — progress log

A running log of the 4.0.0 work: one section per feature, in the order the
features were added. Every feature is finished with the same checks:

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
