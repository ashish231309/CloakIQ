# Contributing to CloakIQ

Thanks for taking the time to contribute. CloakIQ is a free, open-source desktop
overlay for Windows, and pull requests are welcome.

## Project architecture

CloakIQ is an Electron app built with:

- **Framework:** Electron 28 + React 18 + Vite 5 + TypeScript
- **Styling:** TailwindCSS + Framer Motion
- **Stealth engine:** Windows `WDA_EXCLUDEFROMCAPTURE` via `koffi` (`electron/stealth.ts`)
- **Speech-to-text:** Deepgram WebSocket API (`src/hooks/useInterviewAudio.ts`)
- **AI providers:** bring your own key — Groq, Gemini, OpenRouter, NVIDIA, OpenAI,
  Anthropic, Grok (`src/lib/ai/`)

## Getting started locally

### Prerequisites

- **Node.js:** 18.x or 20.x
- **npm:** 9+
- **OS:** Windows 10/11 to test native stealth behaviour (the app builds and runs on
  other platforms, but without capture exclusion)

### Setup

```bash
git clone https://github.com/ashish231309/CloakIQ.git
cd CloakIQ
npm install
npm run dev
```

`npm run build` type-checks and bundles the app; `npm run package` produces a Windows
installer in `dist/`.

API keys are entered in the app's Settings screen. Do not commit them, and do not add
a `.env` file with real keys to a pull request.

## Where to help

- 🎤 **Speech-to-text options** — alternatives to Deepgram, or offline transcription.
- 🤖 **New providers** — add a connector under `src/lib/ai/` and register it in
  `src/pages/ApiSetupPage.tsx`.
- 🥷 **Cross-platform stealth** — macOS and Linux equivalents of the Windows overlay.
- 🎨 **Interface** — readability, accessibility, shortcut remapping.

## Pull request checklist

1. `npx tsc -p tsconfig.node.json --noEmit` and `npx tsc -p tsconfig.web.json --noEmit` pass.
2. `npm run build` succeeds.
3. Hotkeys and stealth behaviour still work in `npm run dev`.
4. No API keys or personal secrets are committed.
