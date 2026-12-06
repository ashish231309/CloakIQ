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
