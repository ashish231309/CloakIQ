# Changelog

## Unreleased

### Added

- **Speech recognition can now run entirely on your computer.** In
  setup and in Settings, "Listening" offers two engines: Deepgram
  (online, as before) or TinyASR, a free on-device recognizer. Choosing
  TinyASR downloads its model for your language automatically —
  about 32 MB, once — and from then on your voice never leaves the
  machine and no API key or internet connection is needed to listen.
  Settings also gains a "Delete the model" button to free the space
  when you go back to Deepgram. The Electron app has the same choice:
  a small sidecar process runs the recognizer there while the
  renderer hears the same results as from Deepgram, and both apps
  share the one downloaded model.

- **Branch builds are also on the Releases page now.** Every successful
  branch build mirrors its installers onto a rolling `CloakIQ dev build`
  prerelease, because workflow-artifact downloads hop to Azure blob
  storage (unreachable from some networks, where the download simply
  fails) while release assets come from GitHub's own CDN at a stable
  link. The artifacts are still uploaded per run, unchanged.

- **A native Windows app, built in Rust.** CloakIQ now ships as a second
  desktop app beside the Electron one: the same interview aid with every
  feature — the question detector, live answers, notes and transcript
  history, meeting detection and the stealth rules — with its own
  interface. It stores its keys, settings and profile on your device
  behind Windows Data Protection, offers to read the Electron app's store
  on first run if it is there, and each app stands alone: installing only
  one of them gives the whole product.
- **The Rust app has an installer now.** `CloakIQ-<version>-rust-setup.exe`
  installs it properly — an entry under *Settings → Apps → Installed apps*
  with an uninstaller, a Start-menu shortcut you can search for, and its
  icon — instead of the portable zip, which Windows does not list anywhere.
  The zip stays for anyone who prefers to run it unpacked.
- **Your resume fills the profile.** The setup screen's card reads a PDF,
  Word or text file — or a photo of one — on your device with your own AI
  key and writes what it finds into the profile form; only the provider
  you chose ever sees the file. The import can be stopped and run again,
  and Undo and Remove put the form back afterwards.
- **A record of what the question detector decided.** *Settings → More →
  Question detection → Log what the detector decides* keeps the last 200
  sentences from live mode with the verdict, the reason for it and whether
  Ctrl+0 was pressed right afterwards, so a missed or mistaken question can be
  found. It is off by default, stays on this machine and is never sent
  anywhere; the list can be copied or cleared from the same place.


- **Three more ways to bring your own key: Requesty, Cohere and Hugging Face.**
  Requesty (router.requesty.ai) and Cohere's compatibility endpoint answer
  OpenAI-shaped chat requests with a key you can get by email signup — no
  card. Requesty's free models cover 200 requests a day; Cohere's trial
  key allows 1,000 calls a month. Hugging Face's inference router is
  OpenAI-compatible too, but its free accounts carry no inference credits:
  calls answer until the balance you bought is spent, so it is badged
  CREDITS in Settings and its key is checked against the models listing
  (which spends nothing) rather than with a real request. All three join
  the answer chain after Groq, OpenRouter and NVIDIA and answer without
  pictures. (AMD Radeon Cloud and SambaNova were considered and dropped:
  the first does not work in practice and the second asks for a card.)
- **A provider that says the model is gone is skipped like a bad key.**
  NVIDIA retired its default model (`openai/gpt-oss-20b`, end-of-life
  mid-November 2026) and kept answering 410 "model retired" — the app
  treated that as a temporary fault and asked again on the next
  question. 410 now sticks with 401/403/404 (key, model and account
  fingerprint stays unhealthy for ten minutes) and the catalog carries
  `google/gemma-4-31b-it` in its place. For 402, 403 and 410 the
  provider's own message is now shown in the notice and the key test —
  a Gemini 403 is a project-level refusal (free tier not enabled for
  the project, verification or billing) and Google's wording of it is
  the only thing that tells you which of those it is, where the old
  message just said the key was invalid.
### Changed

- **Shortcuts are recorded, not typed.** Click a shortcut in Settings and
  press the new combination — Esc cancels — instead of typing a name like
  `CommandOrControl+E`. The keys are shown the way people say them
  (`Ctrl + E`).
- **The file picker starts where files are.** It opens in Downloads, with
  Downloads, Documents, Desktop, Pictures, Home and This PC (the drives)
  at the top of every folder, and lists only files the app can read.
- **Settings no longer offers to import from the Electron app.** That
  already happened on the first run; the button only repeated it.
- **The CloakIQ logo is in the header** — the same artwork as the app
  icon — instead of a placeholder diamond; the home, setup and history
  screens are tighter and the answer pane has a proper empty state.
- **The Rust app wears the Electron app's look.** The one lime accent of
  `src/lib/theme.ts` instead of orange, its neutral greys and hairline
  borders, 16px cards, the 20px window radius and the Inter Tight font —
  the palette, radii and chrome of the app it stands next to.
- **Questions are recognised by what was said, not by how it was phrased.**
  Each sentence and clause is now read on its own, so a question inside a
  longer sentence counts ("the cache is full, how would you fix it"), a
  statement that merely contains a question word does not ("how it works",
  "how changes are deployed"), and acknowledgements and call logistics never
  do ("okay", "can you hear me", "is that okay"). Questions in Hindi-English
  and in Spanish, French, German, Portuguese, Italian, Dutch, Russian, Polish,
  Indonesian, Vietnamese, Arabic, Turkish, Chinese, Japanese and Korean are
  recognised as well.
- **Short follow-ups right after an answer are picked up.** For 30 seconds
  after an answer, a short phrase such as "your notice period" counts as the
  next question; an acknowledgement in between ("okay, good") does not end
  that, a real statement does. The first 20 seconds of a call are stricter:
  only a clear question or a task counts.
- **Doubtful words are not answered.** When the speech engine is unsure about
  what it heard, only an unmistakable question is answered. Ctrl+0 still
  sends anything.
- **A finished question is answered sooner, an unfinished one is not answered
  at all.** A question that reads as complete is answered 0.2 s after the
  engine reports that the speaker has stopped (0.4 s before). One that stops
  mid-sentence ("how would you design a…") waits: it is not answered from the
  idle timer while the speaker may still be talking, and if the speaker starts
  again before the answer begins, it waits for the new words.

### Fixed

- **A reasoning model's working no longer reaches the answer panel.**
  Models that think out loud (Nemotron, DeepSeek, GLM and Qwen thinking
  modes, reached through Requesty, the Hugging Face router and similar
  gateways) put their chain-of-thought in the answer text itself,
  `<think>…</think>` and all — and it was shown verbatim as if it were
  the reply. Every provider now passes its text through a think filter
  (stateful, so a tag split across stream chunks is still caught) before
  anything is shown, in both apps. Anthropic also had a latent version
  of the same bug: only the first content block was read, so an answer
  opening with a thinking block came back empty; all text blocks are
  read now, in order.
- **Requesty, Cohere and Hugging Face keys test and answer in the Electron
  app now.** Their main-process proxies had been registered inside the
  Anthropic handler's response callback, so they only existed after an
  Anthropic call happened to finish — testing one of those keys first
  failed with "No handler registered for cloakiq:requesty-api-call".
  They are registered at startup like every other channel, and a unit
  test now checks that no handler is ever nested inside another.
- **A missing NVIDIA or Gemini model is replaced from the account's own
  listing instead of failing the answer.** Both catalogs are snapshots
  and models retire without notice (NVIDIA's free endpoints answer 410;
  a model this account never had answers 404). When the chosen model
  answers 404 or 410, the app reads the provider's models listing — the
  same read the key test makes — picks a stand-in (a catalog model this
  account actually lists first, then the first listed chat/flash model)
  and asks that once. A Gemini 403 is a project-level refusal (free tier
  not enabled for the project, verification, billing) that no model
  choice cures; its full message is still shown.

- **NVIDIA's retired model no longer fails every answer with 410.**
  The shipped default (`openai/gpt-oss-20b`) was retired by NVIDIA in
  November 2026; the catalog now leads with `google/gemma-4-31b-it`,
  and a 410 is remembered like a bad key so the next question goes to
  another model or provider instead of asking the retired one again.

- **Gemini and NVIDIA answer again when their key is the chosen one.**
  Testing a key proved only that the key exists; answering with it went
  through two more faults. NVIDIA's three listed models all refuse chat
  completions today — one answers 404 "Function not found for account"
  despite sitting in the models list the key test reads, one never
  answers at all — replaced with three models each confirmed answering
  live. Gemini 3.x models refuse the app's thinking-off request with a
  bare 400 that never names the offending field, so the old retry (which
  waited for the word "thinking") never fired; the config is now chosen
  per model family — 3.6 Flash and 3.1 Flash-Lite take the minimal
  thinking level, 3.8 Flash takes low — and steps down twice on any 400
  before giving up. And the answer path no longer asks a provider for a
  model its catalog no longer lists: a retired model saved in settings
  used to fail every answer until re-picked by hand.
- **A fresh Gemini key is no longer called invalid.** Trying a Gemini key
  asked a model that never existed — `gemini-3.5-flash` was the fallback
  in both apps (and the Electron app's built-in default) — so Google
  answered 404 for a model that isn't there and the app reported the key
  itself as invalid, however new it was; every other provider's test asks
  something real, which is why only Gemini failed. The key is now tried
  against the models listing, which needs no particular model to exist,
  the fallback is gone in both apps, and the Electron app migrates a saved
  `gemini-3.5-flash` to `gemini-3.6-flash` with its other dead models.
- **The window no longer comes up black.** After the capture exclusion
  went on, or after Hide and Show, Windows could be left showing a blank
  frame for the window even though the app was drawing. The frame change
  the taskbar style needs is now done once, for that style only, and the
  app asks for fresh frames just after it is dressed and just after it
  reappears.
- **Resumes in modern PDFs open now.** A PDF whose cross-reference table
  is a stream (what Chrome, Word and most current editors write), or a
  hybrid file with part of the table in a stream, was refused as
  damaged: the stream was never actually read, and the objects inside
  object streams were looked up by the wrong number. Both forms now
  read, with tests.
- **Picking a file retries a momentary lock** (a scanner or preview
  holding a just-downloaded file), opens folder links as folders, and
  when a file still cannot be read, the card and the startup log say
  which file and why, instead of a bare "couldn't read".
- **The window stays off the taskbar, and Hide puts it away entirely.**
  The tool-window style is now put on the window — with the frame change
  Windows needs to re-read it — before it is shown and checked again
  every second, so no taskbar button appears and the window is never
  left on screen as a black box in a screenshot. The startup log records
  that the window was dressed.
- **History reads like the call it was.** A saved session opens with its
  company, role, date and length, then one row per spoken line: the
  interviewer in plain rows, your words marked, and each answer tinted
  with the accent — instead of one block of log text. The session list
  itself is compact rows now, not screen-sized cards.
- **A resume error says which file it could not read**, in a card that
  looks like an error, with its buttons at their natural width.
- **Double-clicking the Rust app now opens it on a machine without
  OpenGL.** When the graphics driver cannot make an OpenGL context, the
  app starts again with Slint's software renderer and shows the same
  interface; the startup log records which renderer ran.
- **Settings opens outside a call.** The panel was only wired into the
  interview screen, so the Settings button on the home screen and the
  setup screens did nothing visible. It now replaces the screen it was
  opened from everywhere, and the interview screen keeps its own place
  for it.
- **A start-up failure of the Rust app is written down.** The windowed
  build has no console, so a failure at start used to close without a
  word. Every run now keeps `%APPDATA%\CloakIQ\startup.log`: the version
  and renderer backend it started with, each step that passed, and the
  message of the step that failed or panicked.

## 4.1.0 — 21 December 2026

### Added

- **A test that finds the fastest model for you.** *Settings → API Keys →
  Fastest model → Test all models* sends one short prompt to every model of
  every provider that has a key and is not switched off — twice, and the faster
  reply counts — and makes the fastest standard-quality model the default
  provider and model. Nothing runs until you press it. It can be stopped at any
  point: the times measured so far are kept and the default is left as it was.
  Every measured model is then listed fastest first, and any of them can be
  made the default with **Use**. Small “lite” models are measured and listed
  but are not chosen automatically. If the new default fails, another Ready
  provider still answers that one reply, exactly as before.

### Fixed

- **The opacity slider in Settings could not be seen.** Its line is drawn in
  white for the dark bottom bar, which disappears on the light Settings card.
  The slider now has a visible track, a filled part up to the thumb, and a
  thumb with a white ring.
- **The fastest model was not always the fastest model.**
  - Only the first eight models of a provider were timed, so on OpenRouter half
    of the models could never be labelled or chosen. Every model is timed now.
  - A model that had been retired kept its old time for ever and could still be
    picked as the default. A model that is tested and does not answer while its
    siblings do now loses its measurement.
  - Switching to another provider in Settings used its first listed model even
    when a faster one had been measured for it. It now uses the fastest
    measured model, unless a model was chosen by hand for that provider.
  - In the setup wizard, *Save & Continue* could be pressed while the timing
    was still running, which saved the first listed model instead of the
    fastest. It now waits for the timing to finish.
  - The timing could not be interrupted, and it ignored its own timeout for the
    two providers that are called through the main process. It now stops at
    once when asked and never waits longer than eight seconds for one model.
- **A provider that answers in place of another now uses its fastest model.**
  When the chosen provider fails, the provider that answers used its first
  listed model. It now uses its fastest recently measured standard-quality
  model; a screenshot still goes to the first listed model, the one known to
  accept images. Which provider answers, and when, has not changed.

- **Controls that stopped responding.** After a keyboard shortcut the overlay
  lets clicks fall through, so the app underneath stays usable. It used to stay
  that way until the pointer left the window and came back, which left Settings
  and the start screen unclickable. Whether the window takes the mouse is now
  worked out from where the pointer is, several times a second: a button under
  the pointer always responds, and a click on the empty area around the cards
  always falls through.
- **Settings inside a call.** Clicking in the Settings panel opened from the
  bottom bar moved the window instead of pressing the button. Every control in
  the overlay is now outside the window's drag area; the title strip and the
  gap in the bottom bar are the places to drag from.
- **The overlay in a small window.** The bottom bar no longer cuts off the
  controls on the right in a narrow window. Every control stays: the bar wraps
  onto a second row when it has to, and words are dropped before controls are.
  The transcript is left out when the window is too short to stack it without
  squeezing the answer, the answer panel shortens its status instead of pushing
  its buttons out of view, and the audio test opened from Settings stays inside
  the panel in a short window.
- **The taskbar.** The overlay no longer gets a taskbar button. The window is
  created as a tool window, and the request to stay off the taskbar is repeated
  every time the window is shown or restored and after the taskbar restarts.

## 4.0.0 — 3 December 2026

The first release with a changelog; earlier versions are on the
[releases page](https://github.com/ashish231309/CloakIQ/releases).

### Removed

- **The built-in updater.** CloakIQ no longer checks for, downloads or installs
  updates, and makes no request of its own at start-up. A new version is
  installed by running its installer over the old one.
- **The update banner** in Settings.

### Reliability and speed

- **Any provider error now falls back to the next one.** A rate limit, a server
  error, a network failure or a model that cannot see images all move on to the
  next configured provider instead of ending the answer; the switch is shown
  on screen.
- **The fastest healthy provider goes first.** The order is rebuilt from the
  first-word times measured during the session; you can turn the automatic
  switch off in Settings.
- **Answers start sooner.** The prompt sent during a live interview is shorter,
  the connection to every configured provider is kept warm, and a slow first
  choice is hedged with a second request after three seconds.
- **The end of speech is detected by the transcription engine**, not by a fixed
  timer, so an answer starts as soon as the interviewer stops talking.
- **The time to the first word is shown under every answer** and in the speed
  log in Settings.

### New features

- **Meeting detection.** When Zoom, Teams, Webex, Slack, Discord, WhatsApp,
  Lark or Chime starts a call, CloakIQ offers to listen; when the call ends it
  offers to stop and save. It looks only at the list of running programs.
- **Notes after the call.** The transcript is summarised into notes (summary,
  questions asked, how you answered, follow-ups, what to improve) and saved
  with the session.
- **Transcript export.** Save the whole session as a text file in Downloads, or
  copy it to the clipboard.
- **Regular-call mode.** A call that is not a job interview gets short talking
  points, no resume facts, and its own notes template.
- **Attachments in chat.** Attach a PDF, Word file, text file or image.
- **Language switch during a call** from the bottom bar, and a window-opacity
  slider beside it.
- **Answer list.** Search every answer of the session, mark up to ten of them
  and jump to any of them; marks are saved with the session.
- **Thumbs up and down** on an answer, kept with the session and shown in
  History.
- **Answer text size** 12 / 16 / 20 / 24 px, from the answer panel or Settings.
- **Stealth self-check.** Windows is asked whether the overlay is really
  excluded from capture, and Settings shows the answer. There is still no
  switch that turns stealth off.

### Look

- **A bottom bar** replaces the top tabs: Listen, Auto, Answer, Screen, Chat on
  the left; state, timer, language, opacity, Hide, More and End call on the
  right.
- **A transcript panel** beside the answer, with question markers and speaker
  labels; it stacks above the answer in a narrower window.
- **An answer panel** with a status label, the quoted question, collapsible
  Key steps / Code / Explanation sections, copy and thumbs.
- **A lime accent on neutral greys**, hairline borders, no shadows, and fonts
  that are bundled with the app (nothing is loaded from a font host).
