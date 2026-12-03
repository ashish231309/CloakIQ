<p align="center"><img src="icon.png" width="120" alt="CloakIQ logo" /></p>

<h1 align="center">CloakIQ</h1>
<p align="center">A private, account-free AI interview assistant for Windows.</p>

---

CloakIQ is a desktop overlay that listens to your interview, reads your screen and
writes the answer for you — while staying out of the way of whatever you are sharing.

- **No account, no ads, no limits.** There is nothing to sign up for and no server to
  talk to. Every feature is unlocked from the first launch.
- **Your keys, your device.** You bring your own AI provider key. Keys, settings and
  history stay on your machine and are sent only to the provider you chose.
- **Invisible to screen capture.** On Windows the overlay is excluded from screen
  sharing and recording at the OS level (`WDA_EXCLUDEFROMCAPTURE`), so it never shows
  up in Zoom, Meet, Teams or a recording.
- **Works with the model you want.** Groq, Gemini, OpenRouter, NVIDIA, OpenAI,
  Anthropic and Grok are all supported, and you can switch at any time.

## Download

Grab the latest `CloakIQ-*-setup.exe` from the
[Releases page](https://github.com/ashish231309/CloakIQ/releases/latest) and install it.
Windows 10 or 11 is required for the capture-exclusion stealth mode.

## Getting started

1. **Add your keys.** Open *Settings → AI provider* and paste a key for the provider
   you want to use. For live answers, also add a [Deepgram](https://console.deepgram.com)
   key under *Audio* — it is what turns the interviewer's voice into text.
2. **Set up the interview.** Enter the company, the role and anything else that
   matters. You can also drop in a resume (PDF, DOCX, TXT or a photo of one) and
   CloakIQ will fill in your profile from it.
3. **Start.** CloakIQ shrinks to an overlay you can drive entirely from the keyboard.

## Features

| | |
| :--- | :--- |
| 🎙️ **Live answers** | Listens to all system audio, transcribes it and answers as soon as the interviewer stops speaking. Replies are short and written to be said out loud, for any kind of interview — technical, behavioural, HR, sales. |
| 🧭 **You choose when to move on** | A new answer never replaces the one you are reading. It waits behind a "N new" badge until you press `Ctrl + N`. |
| 📸 **Screen analysis** | One shortcut captures the screen, compresses it and asks a vision model to solve what is on it. |
| 💬 **Chat** | Ask follow-ups, ask for a simpler explanation, or paste a question. |
| 📄 **Resume context** | Imported resume facts are woven into every answer, so examples come from your own experience. |
| 🕵️ **Stealth** | Capture exclusion, always-on-top, no taskbar entry, click-through, adjustable opacity and system-wide hotkeys. |
| ↔️ **Resizable** | Drag the right edge, bottom edge or corner grip — or use `Ctrl + Shift + Arrow keys`. The size is remembered between launches. |
| 🗂️ **Session history** | Every question and answer is kept for the session and saved locally so you can review it later. |

## Keyboard shortcuts

Every shortcut is global — it works while Zoom, your IDE or the browser has focus —
and the main ones can be remapped in *Settings → Shortcuts*.

| Shortcut | Action |
| :--- | :--- |
| `Ctrl + E` | Capture the screen and solve it (also `Ctrl + Shift + S`) |
| `Ctrl + Enter` | Ask the AI to answer the current question |
| `Ctrl + 0` | Send the transcript to the AI without waiting for silence |
| `Ctrl + N` | Jump to the latest answer |
| `Ctrl + 8` / `Ctrl + 2` | Previous / next answer |
| `Ctrl + G` | Start over |
| `Ctrl + B` | Show / hide the overlay (also `Ctrl + Shift + H`) |
| `Ctrl + Arrow keys` | Move the overlay |
| `Ctrl + Shift + Arrow keys` | Make the overlay larger or smaller |

The full list, including how each one is wired up, is in [SHORTCUTS.md](SHORTCUTS.md).

## Privacy

CloakIQ has no backend and no telemetry.

- **Stored on your device:** your API keys, settings, interview profile, resume facts
  and session history.
- **Sent to your AI provider:** the question, your profile context and, for screen
  analysis, the compressed screenshot.
- **Sent to Deepgram:** the interview audio, when live answers are running.
- **Sent to GitHub:** a version check for app updates, which you can ignore.

See [SECURITY.md](SECURITY.md) for the details.

## Build from source

Requirements: Node.js 18 or 20 and npm. Windows is needed to test stealth mode.

```bash
git clone https://github.com/ashish231309/CloakIQ.git
cd CloakIQ
npm install
npm run dev        # run in development
npm run build      # type-check and bundle
npm run package    # build a Windows installer into dist/
```

## Releases

Pushing a tag that matches the version in `package.json` builds the Windows
installer on GitHub Actions and publishes it as a GitHub release, which is where
the app's built-in updater looks for new versions.

```bash
npm version 3.6.0      # bumps package.json and tags v3.6.0
git push --follow-tags
```

Every other push and pull request is type-checked and bundled. A manual run from
the Actions tab builds the installer without publishing it.

## Project layout

```
electron/     main process: window, stealth, hotkeys, screen capture, tray
src/          renderer: pages, components, AI providers, audio, resume import
public/       static assets
```

## License

[MIT](LICENSE) © Ashish Kumar

CloakIQ is a tool, not a guarantee: use it in line with the rules of whatever
interview or assessment you are taking.
