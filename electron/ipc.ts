import { app, ipcMain } from "electron";
import fs from "fs";
import path from "path";
import { captureFullScreen } from "./capture";
import { getStealthStatus } from "./stealth";
import { updateHotkeys, DEFAULT_SHORTCUTS, type ShortcutBindings } from "./hotkeys";
import Store from "electron-store";
import https from "https";
import http from "http";
import {
  deleteTinyasrModels,
  finalizeTinyasr,
  pushTinyasrAudio,
  startTinyasr,
  startTinyasrDownload,
  stopTinyasr,
  tinyasrStatus,
} from "./tinyasr";

const store = new Store({
  name: "cloakiq-data",
  encryptionKey: "cloakiq-secure-key-v1",
  defaults: {
    settings: {
      activeProvider: "gemini",
      // gemini-3.5-flash never existed: every brand-new user started on a
      // model that 404s, and the key test then called their key invalid.
      // gemini-3.6-flash is the catalog's first Gemini model; older dead
      // models are migrated to it in get-settings below.
      activeModel: "gemini-3.6-flash",
      interviewType: "dsa",
      language: "python",
      apiKeys: {
        gemini: "",
        openai: "",
        anthropic: "",
        groq: "",
      },
    },
    history: [],
    savedProfile: null,
    shortcuts: DEFAULT_SHORTCUTS,
  },
});

/** The overlay size the user last chose, or null when there isn't a valid one. */
export function getStoredWindowSize(): { width: number; height: number } | null {
  const size = store.get("windowSize") as { width?: unknown; height?: unknown } | undefined;
  if (size && Number.isFinite(size.width) && Number.isFinite(size.height)) {
    return { width: Math.round(size.width as number), height: Math.round(size.height as number) };
  }
  return null;
}

export function setStoredWindowSize(size: { width: number; height: number }): void {
  store.set("windowSize", { width: size.width, height: size.height });
}

export function getStoredShortcuts(): ShortcutBindings {
  // Merge over defaults so a store saved before a new action existed still
  // gets that action's default binding instead of `undefined`.
  return { ...DEFAULT_SHORTCUTS, ...(store.get("shortcuts") as Partial<ShortcutBindings> | undefined) };
}

export function registerIpcHandlers(): void {
  // Full-screen capture
  ipcMain.handle("cloakiq:capture-fullscreen", async () => {
    try {
      return await captureFullScreen();
    } catch (error) {
      console.error("Failed to capture fullscreen:", error);
      throw error;
    }
  });

  // Legacy capture handlers (kept for compatibility)
  // Keyboard shortcuts
  // The most recent stealth read-back (null until the first check).
  ipcMain.handle("cloakiq:stealth-status", () => getStealthStatus());

  ipcMain.handle("cloakiq:get-shortcuts", () => getStoredShortcuts());

  ipcMain.handle("cloakiq:update-shortcuts", (_event, bindings: ShortcutBindings) => {
    if (!bindings || typeof bindings !== "object") return { ok: false, failed: [] };
    const merged = { ...DEFAULT_SHORTCUTS, ...bindings };
    const result = updateHotkeys(merged);
    if (result.ok) store.set("shortcuts", merged);
    return result;
  });

  ipcMain.handle("cloakiq:reset-shortcuts", () => {
    const result = updateHotkeys(DEFAULT_SHORTCUTS);
    store.set("shortcuts", DEFAULT_SHORTCUTS);
    return result;
  });

  // Settings
  // Model IDs Google has since pulled for the "AQ."-format Auth Keys it now
  // issues by default — 404s on every call, looked exactly like "Invalid API
  // key" to users. New installs get the fixed default (see above), but
  // existing users already have one of these saved in their store, which the
  // `defaults` block above only applies when no value exists at all — so
  // migrate it forward here instead.
  const DEAD_GEMINI_MODELS = ["gemini-2.5-flash", "gemini-2.0-flash", "gemini-2.5-pro", "gemini-2.5-flash-lite", "gemini-3.5-flash"];
  // Groq shuts these two down 08/16/26 (console.groq.com/docs/deprecations).
  const DEAD_GROQ_MODELS = ["llama-3.3-70b-versatile", "llama-3.1-8b-instant"];
  // TinyASR on-device transcription: the model download and the
  // sidecar the audio hook pushes frames to (see electron/tinyasr.ts).
  ipcMain.handle("cloakiq:tinyasr-status", (_event, language: string) =>
    tinyasrStatus(typeof language === "string" ? language : ""),
  );
  ipcMain.handle("cloakiq:tinyasr-download", (_event, language: string) =>
    startTinyasrDownload(typeof language === "string" ? language : ""),
  );
  ipcMain.handle("cloakiq:tinyasr-delete", () => {
    deleteTinyasrModels();
  });
  ipcMain.handle("cloakiq:tinyasr-start", (_event, opts: { language?: string }) =>
    startTinyasr(typeof opts?.language === "string" ? opts.language : ""),
  );
  ipcMain.on("cloakiq:tinyasr-push", (_event, data: Uint8Array) => {
    pushTinyasrAudio(data);
  });
  ipcMain.on("cloakiq:tinyasr-finalize", () => {
    finalizeTinyasr();
  });
  ipcMain.on("cloakiq:tinyasr-stop", () => {
    stopTinyasr();
  });

  ipcMain.handle("cloakiq:get-settings", () => {
    const settings = store.get("settings") as any;
    if (settings?.activeProvider === "gemini" && DEAD_GEMINI_MODELS.includes(settings.activeModel)) {
      settings.activeModel = "gemini-3.6-flash";
      store.set("settings", settings);
    }
    if (settings?.activeProvider === "groq" && DEAD_GROQ_MODELS.includes(settings.activeModel)) {
      settings.activeModel = "openai/gpt-oss-120b";
      store.set("settings", settings);
    }
    return settings;
  });

  ipcMain.handle("cloakiq:save-settings", (_event, settings: any) => {
    // Fix #7: validate settings is a plain object before saving
    if (settings && typeof settings === "object" && !Array.isArray(settings)) {
      store.set("settings", settings);
    }
  });

  // History
  ipcMain.handle("cloakiq:get-history", () => {
    return store.get("history") || [];
  });

  ipcMain.handle("cloakiq:save-history", (_event, history: any[]) => {
    // Fix: validate history is an array and cap at 30 items to keep store JSON lightweight
    if (Array.isArray(history)) {
      store.set("history", history.slice(0, 30));
    }
  });

  // Transcript export. Writes straight to the user's Downloads folder
  // with a generated name: no native save dialog, because a system dialog is a
  // window the capture exclusion does not cover.
  ipcMain.handle("cloakiq:export-transcript", async (_event, payload: { fileName?: unknown; content?: unknown }) => {
    try {
      const raw = typeof payload?.fileName === "string" ? payload.fileName : "";
      const base = raw.replace(/[^a-zA-Z0-9._-]/g, "-").replace(/-{2,}/g, "-").replace(/^[-.]+/, "").slice(0, 120);
      const name = base ? (base.toLowerCase().endsWith(".txt") ? base : `${base}.txt`) : "CloakIQ-transcript.txt";
      const target = path.join(app.getPath("downloads"), name);
      await fs.promises.writeFile(target, String(payload?.content ?? ""), "utf8");
      return { ok: true, path: target };
    } catch (error) {
      return { ok: false, error: error instanceof Error ? error.message : String(error) };
    }
  });

  // Saved Profile
  ipcMain.handle("cloakiq:get-saved-profile", () => {
    return store.get("savedProfile") || null;
  });

  ipcMain.handle("cloakiq:save-profile", (_event, profile: any) => {
    // Fix: validate profile is object or null
    if (profile === null || (profile && typeof profile === "object" && !Array.isArray(profile))) {
      store.set("savedProfile", profile);
    }
  });

  // NVIDIA API proxy - bypass CORS
  ipcMain.handle("cloakiq:nvidia-api-call", async (_event, { apiKey, body }: { apiKey: string; body: any }) => {
    return new Promise((resolve, reject) => {
      const postData = JSON.stringify(body);
      const options = {
        hostname: "integrate.api.nvidia.com",
        port: 443,
        path: "/v1/chat/completions",
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Authorization": `Bearer ${apiKey}`,
          "Content-Length": Buffer.byteLength(postData),
        },
      };

      const req = https.request(options, (res) => {
        let data = "";
        res.on("data", (chunk) => { data += chunk; });
        res.on("end", () => {
          if (res.statusCode && res.statusCode >= 200 && res.statusCode < 300) {
            resolve({ ok: true, status: res.statusCode, data });
          } else {
            resolve({ ok: false, status: res.statusCode, data });
          }
        });
      });

      req.on("error", (error) => {
        reject(error);
      });
      // Nothing in this call ever had a timeout — a connection that opens but
      // never gets a response (dead network, restrictive proxy silently
      // dropping packets) left the renderer's await hanging forever with no
      // error, no timeout, and no way to recover except restarting the app.
      req.setTimeout(30000, () => req.destroy(new Error("NVIDIA request timed out after 30s")));

      req.write(postData);
      req.end();
    });
  });

  // NVIDIA key test — cheap GET, no completion tokens spent, same CORS bypass as above
  ipcMain.handle("cloakiq:nvidia-test-key", async (_event, { apiKey }: { apiKey: string }) => {
    return new Promise((resolve, reject) => {
      const options = {
        hostname: "integrate.api.nvidia.com",
        port: 443,
        path: "/v1/models",
        method: "GET",
        headers: { "Authorization": `Bearer ${apiKey}` },
      };

      const req = https.request(options, (res) => {
        let data = "";
        res.on("data", (chunk) => { data += chunk; });
        res.on("end", () => {
          if (res.statusCode && res.statusCode >= 200 && res.statusCode < 300) {
            resolve({ ok: true, status: res.statusCode, data });
          } else {
            resolve({ ok: false, status: res.statusCode, data });
          }
        });
      });

      req.on("error", (error) => reject(error));
      req.setTimeout(15000, () => req.destroy(new Error("NVIDIA key test timed out after 15s")));
      req.end();
    });
  });

  // Anthropic API proxy - bypass CORS
  ipcMain.handle("cloakiq:anthropic-api-call", async (_event, { apiKey, body }: { apiKey: string; body: any }) => {
    return new Promise((resolve, reject) => {
      const postData = JSON.stringify(body);
      const options = {
        hostname: "api.anthropic.com",
        port: 443,
        path: "/v1/messages",
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "x-api-key": apiKey,
          "anthropic-version": "2023-06-01",
          "Content-Length": Buffer.byteLength(postData),
        },
      };

      const req = https.request(options, (res) => {
        let data = "";
        res.on("data", (chunk) => { data += chunk; });
        res.on("end", () => {
          if (res.statusCode && res.statusCode >= 200 && res.statusCode < 300) {
            resolve({ ok: true, status: res.statusCode, data });
          } else {
            resolve({ ok: false, status: res.statusCode, data });
          }
        });
      });

      req.on("error", (error) => {
        reject(error);
      });
      req.setTimeout(30000, () => req.destroy(new Error("Anthropic request timed out after 30s")));

      req.write(postData);
      req.end();
    });
  });

  // Requesty API proxy - bypass CORS (same shape as the NVIDIA proxy above)
  ipcMain.handle("cloakiq:requesty-api-call", async (_event, { apiKey, body }: { apiKey: string; body: any }) => {
    return new Promise((resolve, reject) => {
      const postData = JSON.stringify(body);
      const options = {
        hostname: "router.requesty.ai",
        port: 443,
        path: "/v1/chat/completions",
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Authorization": `Bearer ${apiKey}`,
          "Content-Length": Buffer.byteLength(postData),
        },
      };

      const req = https.request(options, (res) => {
        let data = "";
        res.on("data", (chunk) => { data += chunk; });
        res.on("end", () => {
          if (res.statusCode && res.statusCode >= 200 && res.statusCode < 300) {
            resolve({ ok: true, status: res.statusCode, data });
          } else {
            resolve({ ok: false, status: res.statusCode, data });
          }
        });
      });

      req.on("error", (error) => {
        reject(error);
      });
      req.setTimeout(30000, () => req.destroy(new Error("Requesty request timed out after 30s")));

      req.write(postData);
      req.end();
    });
  });


  // Hugging Face API proxy - bypass CORS (same shape as the NVIDIA proxy above)
  ipcMain.handle("cloakiq:huggingface-api-call", async (_event, { apiKey, body }: { apiKey: string; body: any }) => {
    return new Promise((resolve, reject) => {
      const postData = JSON.stringify(body);
      const options = {
        hostname: "router.huggingface.co",
        port: 443,
        path: "/v1/chat/completions",
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Authorization": `Bearer ${apiKey}`,
          "Content-Length": Buffer.byteLength(postData),
        },
      };

      const req = https.request(options, (res) => {
        let data = "";
        res.on("data", (chunk) => { data += chunk; });
        res.on("end", () => {
          if (res.statusCode && res.statusCode >= 200 && res.statusCode < 300) {
            resolve({ ok: true, status: res.statusCode, data });
          } else {
            resolve({ ok: false, status: res.statusCode, data });
          }
        });
      });

      req.on("error", (error) => {
        reject(error);
      });
      req.setTimeout(30000, () => req.destroy(new Error("Hugging Face request timed out after 30s")));

      req.write(postData);
      req.end();
    });
  });

  // Hugging Face key test \u2014 a models listing, no inference credits spent (like NVIDIA's test above)
  ipcMain.handle("cloakiq:huggingface-test-key", async (_event, { apiKey }: { apiKey: string }) => {
    return new Promise((resolve, reject) => {
      const options = {
        hostname: "router.huggingface.co",
        port: 443,
        path: "/v1/models",
        method: "GET",
        headers: { "Authorization": `Bearer ${apiKey}` },
      };

      const req = https.request(options, (res) => {
        let data = "";
        res.on("data", (chunk) => { data += chunk; });
        res.on("end", () => {
          if (res.statusCode && res.statusCode >= 200 && res.statusCode < 300) {
            resolve({ ok: true, status: res.statusCode, data });
          } else {
            resolve({ ok: false, status: res.statusCode, data });
          }
        });
      });

      req.on("error", (error) => reject(error));
      req.setTimeout(15000, () => req.destroy(new Error("Hugging Face key test timed out after 15s")));
      req.end();
    });
  });
  // Cohere API proxy - bypass CORS (same shape as the NVIDIA proxy above)
  ipcMain.handle("cloakiq:cohere-api-call", async (_event, { apiKey, body }: { apiKey: string; body: any }) => {
    return new Promise((resolve, reject) => {
      const postData = JSON.stringify(body);
      const options = {
        hostname: "api.cohere.ai",
        port: 443,
        path: "/compatibility/v1/chat/completions",
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Authorization": `Bearer ${apiKey}`,
          "Content-Length": Buffer.byteLength(postData),
        },
      };

      const req = https.request(options, (res) => {
        let data = "";
        res.on("data", (chunk) => { data += chunk; });
        res.on("end", () => {
          if (res.statusCode && res.statusCode >= 200 && res.statusCode < 300) {
            resolve({ ok: true, status: res.statusCode, data });
          } else {
            resolve({ ok: false, status: res.statusCode, data });
          }
        });
      });

      req.on("error", (error) => {
        reject(error);
      });
      req.setTimeout(30000, () => req.destroy(new Error("Cohere request timed out after 30s")));

      req.write(postData);
      req.end();
    });
  });
}
