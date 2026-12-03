# ⌨️ CloakIQ — Keyboard shortcuts

Every shortcut below is global: it fires while Zoom, your IDE or the browser has
focus, so you never have to click the overlay during an interview. The main ones can
be remapped in *Settings → Shortcuts*.

| Shortcut | Action | What it does |
| :--- | :--- | :--- |
| `Ctrl + E` | **Screenshot** | Captures the screen, compresses it and asks the AI to solve it. (Alias: `Ctrl + Shift + S`) |
| `Ctrl + Enter` | **Ask AI** | Answers the current question without taking a new screenshot. |
| `Ctrl + 0` | **Send to AI** | Sends the live transcript to the AI immediately instead of waiting for silence. |
| `Ctrl + N` | **Latest answer** | Jumps straight to the newest answer. |
| `Ctrl + 8` | **Previous answer** | Moves back one answer. |
| `Ctrl + 2` | **Next answer** | Moves forward one answer. |
| `Ctrl + G` | **Start over** | Resets the session — transcript, screenshots and answers. |
| `Ctrl + B` | **Show / hide** | Hides or shows the overlay instantly. (Alias: `Ctrl + Shift + H`) |
| `Ctrl + Arrow keys` | **Move** | Moves the overlay 25 px in that direction. |
| `Ctrl + Shift + Arrow keys` | **Resize** | Makes the overlay 50 px larger or smaller in that direction. |

`Ctrl + Shift + Enter` is an alias for `Ctrl + E`.

The overlay has no window frame, so there is nothing to grab by default. Drag the
right edge, the bottom edge or the grip in the bottom-right corner to resize it with
the mouse; the size you leave it at is remembered the next time you start the app.

## How answers move on screen

An answer stays on screen until you move it. When the interviewer asks something
new while you are still reading, the next answer is written in the background and a
"N new" badge appears — press `Ctrl + N` (or `Ctrl + 2`) to go to it. Answers you ask
for yourself (Send, screenshot, follow-up) are shown as soon as they start.

## Where these are handled

Global hotkeys are registered in [`electron/hotkeys.ts`](electron/hotkeys.ts) and
dispatched to the renderer over IPC (see [`electron/ipc.ts`](electron/ipc.ts) and
[`electron/preload.ts`](electron/preload.ts)). Show/hide and screenshot also go
through the Win32 `SetWindowDisplayAffinity` guard in
[`electron/stealth.ts`](electron/stealth.ts) so stealth is re-applied correctly.

If another app already owns a shortcut, CloakIQ says so on launch and you can pick a
different combination in Settings.
