# Changelog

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
