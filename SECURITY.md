# Security Policy

## How your data is handled

CloakIQ is a local desktop app. It has no backend, no user accounts and no telemetry.

1. **Local storage.** Your AI provider keys, Deepgram key, settings, interview
   profile, resume facts and session history are stored on your own machine in the
   app's local data file. Nothing is synced anywhere. Keys are obfuscated in that
   file, not protected against someone who already has access to your Windows account.
2. **Direct API calls.** Answers go straight from the app to the provider you selected
   (Groq, Gemini, OpenRouter, NVIDIA, OpenAI, Anthropic or Grok) over HTTPS, using
   your own key. Transcription goes straight to Deepgram. No request passes through a
   CloakIQ server — there isn't one.
3. **Resume import.** A resume you drop in is parsed on your device. Its text (or page
   images, for scans) is sent only to the provider you picked, to fill in your profile.
4. **Screen capture.** Screenshots are taken locally and compressed before being sent
   to your provider for analysis. They are not stored anywhere else.
5. **Attachments.** A file you attach to a chat message is read on your device; its
   text (or the image itself) is sent only to the provider you picked, as part of
   that message.
6. **Meeting detection.** To notice that a call has started, CloakIQ reads the list
   of running programs and their window titles on your device, the same way Task
   Manager does. It does not capture the screen or the audio, and nothing is sent
   anywhere.
7. **No auto-update.** CloakIQ contains no updater and makes no network request of its
   own: no version check, no download, no telemetry. New versions are installed manually
   from the installer on the GitHub release page.
8. **Stealth.** On Windows the overlay is marked `WDA_EXCLUDEFROMCAPTURE` so that
   screen-sharing and recording software cannot see it. This is an OS-level display
   flag, not a security boundary.

## Reporting a vulnerability

Please report security issues privately through
[GitHub's security advisory form](https://github.com/ashish231309/CloakIQ/security/advisories/new)
for this repository. If that is not available, open an issue that describes the
problem without including exploit details, and we will arrange a private channel.
