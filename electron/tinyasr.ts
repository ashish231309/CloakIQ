// TinyASR in the main process: the model download, and the
// cloakiq-tinyasr-helper sidecar the renderer drives through IPC.
//
// The Rust app links the recognizer in-process; Electron cannot, so
// the helper (a small Rust binary, built by CI and shipped in
// resources/tinyasr/) does the same work behind pipes:
//   stdin  — length-prefixed s16le audio frames (16 kHz mono); a zero
//            length finalizes the open sentence,
//   stdout — one Deepgram-shaped JSON object per line, the very
//            messages the renderer's transcription handler already
//            understands, so nothing downstream of transcription
//            differs between the engines.
//
// Models live in %APPDATA%\CloakIQ\tinyasr\ — the same folder the
// Rust app uses, so a model fetched by one app is found by the other.

import { app, BrowserWindow } from "electron";
import { spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import https from "node:https";
import type { IncomingMessage } from "node:http";
import path from "node:path";
import { pipeline } from "node:stream/promises";
import { createGunzip } from "node:zlib";
import {
  TINYASR_MODELS_BASE_URL,
  TINYASR_VAD_FILE,
  tinyasrPackForLanguage,
  tinyasrPackLabel,
  tinyasrSessionLanguage,
  type TinyAsrDownloadState,
  type TinyAsrStatus,
} from "../src/lib/tinyasr";

function broadcast(channel: string, payload: unknown): void {
  for (const win of BrowserWindow.getAllWindows()) {
    if (!win.isDestroyed()) win.webContents.send(channel, payload);
  }
}

/** Where the downloaded models live — shared with the Rust app. */
export function tinyasrDir(): string {
  return path.join(app.getPath("appData"), "CloakIQ", "tinyasr");
}

function packPath(dir: string, pack: string): string {
  return path.join(dir, `${pack}.tzf`);
}

function vadPath(dir: string): string {
  return path.join(dir, TINYASR_VAD_FILE);
}

function nonEmpty(file: string): boolean {
  try {
    return fs.statSync(file).size > 0;
  } catch {
    return false;
  }
}

/** The models on disk: every pack file, with its size. */
function downloadedPacks(dir: string): TinyAsrStatus["packs"] {
  let names: string[] = [];
  try {
    names = fs.readdirSync(dir);
  } catch {
    return [];
  }
  const packs: TinyAsrStatus["packs"] = [];
  for (const name of names) {
    if (!name.endsWith(".tzf")) continue;
    const pack = name.slice(0, -".tzf".length);
    try {
      const bytes = fs.statSync(path.join(dir, name)).size;
      if (bytes > 0) packs.push({ pack, label: tinyasrPackLabel(pack), bytes });
    } catch {
      // Vanished mid-read (a deletion racing us) — not downloaded.
    }
  }
  return packs;
}

/** What the setup/settings screens and the audio hook need to know. */
export function tinyasrStatus(language: string): TinyAsrStatus {
  const dir = tinyasrDir();
  const session = tinyasrSessionLanguage(language);
  const pack = tinyasrPackForLanguage(session);
  const packs = downloadedPacks(dir);
  let bytes = packs.reduce((sum, p) => sum + p.bytes, 0);
  try {
    bytes += fs.statSync(vadPath(dir)).size;
  } catch {
    // No VAD file yet.
  }
  const ready =
    pack !== null && nonEmpty(packPath(dir, pack)) && nonEmpty(vadPath(dir));
  return {
    language: session,
    pack,
    label: pack ? tinyasrPackLabel(pack) : null,
    known: pack !== null,
    ready,
    bytes,
    packs,
  };
}

// --- The download -----------------------------------------------------

let downloadState: TinyAsrDownloadState = {
  received: 0,
  done: false,
  active: false,
  error: null,
};
let downloadAbort: AbortController | null = null;

function setDownloadState(next: TinyAsrDownloadState): void {
  downloadState = next;
  broadcast("cloakiq:tinyasr-download", next);
}

/** One gzipped model file down, gunzipped in place by rename. */
async function fetchModelFile(
  url: string,
  target: string,
  base: number,
  signal: AbortSignal,
): Promise<void> {
  const part = `${target}.part`;
  let received = 0;
  try {
    // The model host answers with a redirect to its file CDN, which
    // https.get does not follow — follow it here, hop by hop, with
    // the same plain headers (nothing sensitive is ever sent).
    let current = url;
    for (let hop = 0; ; hop++) {
      const response = await new Promise<IncomingMessage>((resolve, reject) => {
        const request = https.get(
          current,
          { headers: { "Accept-Encoding": "identity" }, signal },
          resolve,
        );
        request.on("error", reject);
      });
      const status = response.statusCode ?? 0;
      if ([301, 302, 303, 307, 308].includes(status) && response.headers.location) {
        response.resume();
        if (hop >= 5) throw new Error("The model server kept redirecting.");
        current = new URL(response.headers.location, current).toString();
        continue;
      }
      if (status !== 200) {
        response.resume();
        throw new Error(`Download failed (HTTP ${status || "?"}).`);
      }
      response.on("data", (chunk: Buffer) => {
        received += chunk.length;
        setDownloadState({
          received: base + received,
          done: false,
          active: true,
          error: null,
        });
      });
      await pipeline(response.pipe(createGunzip()), fs.createWriteStream(part));
      break;
    }
  } catch (err) {
    try {
      fs.unlinkSync(part);
    } catch {
      // Already gone.
    }
    if (signal.aborted) throw new Error("Download stopped.");
    throw err instanceof Error ? err : new Error(String(err));
  }
  fs.renameSync(part, target);
}

/**
 * Downloads the voice-activity file (once) and the pack for the
 * language, reporting progress over `cloakiq:tinyasr-download`.
 * Returns the state as it stands right now; the broadcasts carry the
 * rest. Safe to call while a download is running — it is left alone.
 */
export function startTinyasrDownload(language: string): TinyAsrDownloadState {
  if (downloadState.active) return downloadState;
  const dir = tinyasrDir();
  const pack = tinyasrPackForLanguage(tinyasrSessionLanguage(language));
  if (!pack) {
    setDownloadState({
      received: 0,
      done: false,
      active: false,
      error: "TinyASR has no model for this language.",
    });
    return downloadState;
  }
  const controller = new AbortController();
  downloadAbort = controller;
  setDownloadState({ received: 0, done: false, active: true, error: null });
  void (async () => {
    try {
      fs.mkdirSync(dir, { recursive: true });
      let base = 0;
      if (!nonEmpty(vadPath(dir))) {
        await fetchModelFile(
          `${TINYASR_MODELS_BASE_URL}/${TINYASR_VAD_FILE}.gz`,
          vadPath(dir),
          base,
          controller.signal,
        );
        base = downloadState.received;
      }
      await fetchModelFile(
        `${TINYASR_MODELS_BASE_URL}/${pack}.tzf.gz`,
        packPath(dir, pack),
        base,
        controller.signal,
      );
      setDownloadState({
        received: downloadState.received,
        done: true,
        active: false,
        error: null,
      });
    } catch (err) {
      setDownloadState({
        received: downloadState.received,
        done: false,
        active: false,
        error: err instanceof Error ? err.message : String(err),
      });
    } finally {
      if (downloadAbort === controller) downloadAbort = null;
    }
  })();
  return downloadState;
}

/** Deletes every downloaded model, freeing the space. A download in
 * flight is stopped first; a running helper is ended. */
export function deleteTinyasrModels(): void {
  downloadAbort?.abort();
  downloadAbort = null;
  void stopHelper();
  const dir = tinyasrDir();
  let names: string[] = [];
  try {
    names = fs.readdirSync(dir);
  } catch {
    names = [];
  }
  for (const name of names) {
    if (name.endsWith(".tzf") || name.endsWith(".part") || name === TINYASR_VAD_FILE) {
      try {
        fs.unlinkSync(path.join(dir, name));
      } catch {
        // Already gone.
      }
    }
  }
  setDownloadState({ received: 0, done: false, active: false, error: null });
}

// --- The sidecar ------------------------------------------------------

function helperExePath(): string | null {
  const exe =
    process.platform === "win32"
      ? "cloakiq-tinyasr-helper.exe"
      : "cloakiq-tinyasr-helper";
  const candidates = [
    process.env.CLOAKIQ_TINYASR_HELPER,
    path.join(process.resourcesPath, "tinyasr", exe),
    path.join(app.getAppPath(), "resources", "tinyasr", exe),
    path.join(app.getAppPath(), "rust", "target", "release", exe),
    path.join(app.getAppPath(), "rust", "target", "debug", exe),
  ].filter((p): p is string => !!p);
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  return null;
}

let helper: ChildProcess | null = null;
let helperStopRequested = false;
let startWaiter: {
  resolve: (v: { ok: boolean; error?: string }) => void;
} | null = null;

function stopHelper(): Promise<void> {
  const child = helper;
  if (!child) return Promise.resolve();
  helperStopRequested = true;
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      try {
        child.kill();
      } catch {
        // Already gone.
      }
      resolve();
    }, 400);
    timer.unref?.();
    child.once("exit", () => {
      clearTimeout(timer);
      resolve();
    });
    try {
      child.stdin?.end();
    } catch {
      // Already gone.
    }
  });
}

/**
 * Starts the recognizer for one language (stopping any running one
 * first). Resolves when it reports ready; a model it cannot load is
 * answered as `{ ok: false, error }` rather than a hang.
 */
export async function startTinyasr(
  language: string,
): Promise<{ ok: boolean; error?: string }> {
  await stopHelper();
  const dir = tinyasrDir();
  const session = tinyasrSessionLanguage(language);
  const pack = tinyasrPackForLanguage(session);
  if (!pack) {
    return {
      ok: false,
      error: `TinyASR has no ${session} model — choose another language in Settings, or use Deepgram for it.`,
    };
  }
  if (!nonEmpty(packPath(dir, pack)) || !nonEmpty(vadPath(dir))) {
    return {
      ok: false,
      error: "TinyASR model not downloaded — download it in Settings (free, about 32 MB).",
    };
  }
  const exe = helperExePath();
  if (!exe) {
    return { ok: false, error: "The TinyASR helper is missing from this install." };
  }
  helperStopRequested = false;
  const child = spawn(
    exe,
    ["--asr", packPath(dir, pack), "--vad", vadPath(dir), "--lang", session],
    { windowsHide: true, stdio: ["pipe", "pipe", "pipe"] },
  );
  helper = child;
  let readySeen = false;
  child.stdin?.on("error", () => {
    // The helper went away mid-write; its exit speaks for it.
  });
  child.stderr?.setEncoding("utf8");
  child.stderr?.on("data", (chunk: string) => {
    console.warn(`[tinyasr-helper] ${chunk.trimEnd()}`);
  });
  let buffer = "";
  const ready = new Promise<{ ok: boolean; error?: string }>((resolve) => {
    startWaiter = { resolve };
  });
  child.stdout?.setEncoding("utf8");
  child.stdout?.on("data", (chunk: string) => {
    buffer += chunk;
    let idx: number;
    while ((idx = buffer.indexOf("\n")) >= 0) {
      const text = buffer.slice(0, idx).trimEnd();
      buffer = buffer.slice(idx + 1);
      if (!text) continue;
      let parsed: { type?: string; message?: string } | null = null;
      try {
        parsed = JSON.parse(text) as { type?: string; message?: string };
      } catch {
        parsed = null;
      }
      if (parsed?.type === "ready") {
        readySeen = true;
        const waiter = startWaiter;
        startWaiter = null;
        waiter?.resolve({ ok: true });
        continue;
      }
      if (parsed?.type === "error") {
        const waiter = startWaiter;
        startWaiter = null;
        waiter?.resolve({ ok: false, error: parsed.message ?? "TinyASR could not load its model." });
        try {
          child.kill();
        } catch {
          // Already gone.
        }
        continue;
      }
      broadcast("cloakiq:tinyasr-message", text);
    }
  });
  child.on("error", (err) => {
    const waiter = startWaiter;
    startWaiter = null;
    waiter?.resolve({ ok: false, error: `The TinyASR helper could not start: ${err.message}` });
  });
  child.on("exit", (code) => {
    if (helper === child) helper = null;
    const waiter = startWaiter;
    startWaiter = null;
    if (waiter) {
      waiter.resolve({
        ok: false,
        error: `The TinyASR helper exited (code ${code ?? "?"}).`,
      });
      return;
    }
    if (!helperStopRequested && readySeen) broadcast("cloakiq:tinyasr-closed", null);
  });
  return ready;
}

function writeFrame(payload: Buffer): void {
  if (!helper?.stdin?.writable) return;
  const header = Buffer.alloc(4);
  header.writeUInt32LE(payload.length, 0);
  helper.stdin.write(Buffer.concat([header, payload]));
}

/** One frame of 16 kHz mono s16le audio for the recognizer. */
export function pushTinyasrAudio(data: Uint8Array): void {
  writeFrame(Buffer.from(data));
}

/** Finishes the open sentence, as a Deepgram Finalize would. */
export function finalizeTinyasr(): void {
  writeFrame(Buffer.alloc(0));
}

/** Ends the recognizer (the renderer stopped listening). */
export function stopTinyasr(): void {
  void stopHelper();
}
