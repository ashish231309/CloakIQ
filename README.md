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

## About

CloakIQ is a private, account-free AI interview assistant for Windows. It sits over
your call as a small overlay, listens to the interviewer, reads your screen when you
ask, and writes the answer for you — without appearing in screen sharing or recording.

It helps with:

- **Coding and data structures** — arrays, strings, trees, graphs, dynamic programming,
  and the live coding tasks an interviewer gives you.
- **System design and architecture** — how to design a rate limiter, a URL shortener
  or a cache, with the trade-offs and the scaling.
- **Debugging and code review** — what is wrong with this code, why it is slow, how to
  fix it.
- **Behavioural and HR questions** — tell me about yourself, a time you disagreed, your
  strengths, where you see yourself in five years.
- **Salary, notice period and logistics** — the short follow-ups that come right after
  an answer.
- **Role-specific questions** — product, data, sales, design, support and the rest.
- **Follow-ups and clarifications** — ask for a simpler explanation, or a deeper one.
- **Screen analysis** — a problem, code or error on your screen, captured with one
  shortcut.
- **Regular calls and meetings** — talking points instead of a spoken answer, with
  notes afterwards.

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
| 📞 **Meeting detection** | When Zoom, Teams, Webex, Slack, Discord, WhatsApp, Lark or Chime starts a call, CloakIQ offers to listen — and offers to stop and save when it ends. It only reads the list of running programs. |
| 📝 **Notes after the call** | The transcript is turned into notes — summary, questions asked, follow-ups, what to improve — and saved with the session. |
| 📤 **Transcript export** | Save the session as a text file in Downloads, or copy it to the clipboard. |
| 🗣️ **Regular calls** | A call that is not a job interview gets short talking points instead of a spoken answer, and its own notes. |
| 📎 **Attachments** | Attach a PDF, Word file, text file or image to a chat message. |
| 🌐 **Language and opacity** | Switch the transcription language and the window opacity from the bottom bar during the call. |
| 🔁 **Always an answer** | If a provider fails for any reason, the next configured one answers instead, and the switch is shown. |
| ⚡ **Speed** | The fastest healthy provider goes first, and the time to the first word is shown under every answer. |
| 🏁 **Fastest-model test** | An opt-in test in *Settings → API Keys* times every model of every provider you added and makes the fastest one the default. The ranking stays visible, and any model can be used with one click. |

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
- **Sent anywhere else:** nothing. CloakIQ has no update server and makes no
  request of its own; the fonts are bundled with the app.
- **Meeting detection:** the list of running programs and window titles is read
  on your device to notice a call. It is not sent anywhere.

See [SECURITY.md](SECURITY.md) for the details.

## Build from source

Requirements: Node.js 18 or 20 and npm. Windows is needed to test stealth mode.
`npm run check` runs the type-check, the unit tests, the smoke tests, the bundle
and the stealth guard.

```bash
git clone https://github.com/ashish231309/CloakIQ.git
cd CloakIQ
npm install
npm run dev        # run in development
npm run build      # type-check and bundle
npm run package    # build a Windows installer into dist/
```

## Releases

CloakIQ has no built-in updater. To move to a newer version, download its
installer from the [releases page](https://github.com/ashish231309/CloakIQ/releases)
and run it over the old one; your keys, settings and history are kept.

A tagged build (`v4.1.0`) publishes the Windows installer as a GitHub release.
The version in `package.json` and the tag must match, or the workflow stops
before it builds anything.

```bash
npm version 4.1.1      # bumps package.json and package-lock.json, tags v4.1.1
git push --follow-tags
```

A branch that is not `main` can be built without merging or tagging:
`.github/workflows/branch-build.yml` runs on every push to the working branch
and can be started by hand on any branch (*Actions → Branch build → Run
workflow*). It runs the same checks, builds the installer and uploads it as the
workflow artifact `cloakiq-windows-installer`; no release is published.

Changes are listed in [CHANGELOG.md](CHANGELOG.md).
