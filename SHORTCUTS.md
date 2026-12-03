# ⌨️ CloakIQ — Keyboard shortcuts

Every shortcut below is global: it fires while Zoom, your IDE or the browser has
focus, so you never have to click the overlay during an interview. The main ones can
be remapped in *Settings → Shortcuts*.

| Shortcut | Action | What it does |
| :--- | :--- | :--- |
| `Ctrl + E` | **Screenshot** | Captures the screen, compresses it and asks the AI to solve it. (Alias: `Ctrl + Shift + S`) |
| `Ctrl + Enter` | **Ask AI** | Answers the current question without taking a new screenshot. |
| `Ctrl + 0` | **Send to AI** | Sends the live transcript to the AI immediately instead of waiting for silence. |
| `Ctrl + N` | **Next question** | Clears the screen for a fresh answer. |
| `Ctrl + 8` | **Previous answer** | Shows the previous question and answer. |
| `Ctrl + 2` | **Next answer** | Shows the next question and answer. |
| `Ctrl + G` | **Start over** | Resets the session — transcript, screenshots and answers. |
| `Ctrl + B` | **Show / hide** | Hides or shows the overlay instantly. (Alias: `Ctrl + Shift + H`) |
| `Ctrl + Arrow keys` | **Move** | Moves the overlay 25 px in that direction. |

`Ctrl + Shift + Enter` is an alias for `Ctrl + E`.

## Where these are handled

Global hotkeys are registered in [`electron/hotkeys.ts`](electron/hotkeys.ts) and
dispatched to the renderer over IPC (see [`electron/ipc.ts`](electron/ipc.ts) and
[`electron/preload.ts`](electron/preload.ts)). Show/hide and screenshot also go
through the Win32 `SetWindowDisplayAffinity` guard in
[`electron/stealth.ts`](electron/stealth.ts) so stealth is re-applied correctly.

If another app already owns a shortcut, CloakIQ says so on launch and you can pick a
different combination in Settings.
