import type { AIProvider, AIRequestOptions } from "./types";
import { ApiError, toTransportError } from "./types";
import { ThinkFilter } from "./thinkFilter";

// Gemini 3.x Flash models "think" by default: hundreds of hidden tokens are
// generated before the first visible word. Measured on this app's own prompts
// (screenshot -> short answer): ~370-520 thinking tokens per answer, i.e. 3-6s
// before/while anything showed, versus ~2s with thinking off — and identical
// correctness on Two Sum / Trapping Rain Water / Coin Change / Median of Two
// Sorted Arrays / Minimum Window Substring (all passed, run against real tests).
// This app wants short, glanceable answers fast, so thinking is switched off.
// Pro models can't turn thinking off, so they keep their default.
function thinkingConfigFor(model: string): Record<string, unknown> | undefined {
  if (/pro/i.test(model)) return undefined;
  // Gemini 3.x replaced the token budget with a level. "minimal" is the
  // floor on 3.6 Flash and 3.1 Flash-Lite (both confirmed live); 3.8 Flash
  // rejects "minimal" outright ("Thinking level MINIMAL is not supported
  // for this model") and takes "low". Gemini 2.x still takes the budget,
  // where 0 switches thinking off.
  if (/^gemini-[3-9]/i.test(model)) {
    return /^gemini-3\.8-flash$/i.test(model)
      ? { thinkingLevel: "low" }
      : { thinkingLevel: "minimal" };
  }
  return { thinkingBudget: 0 };
}

const GEMINI_MODELS = ["gemini-3.6-flash", "gemini-3.8-flash", "gemini-3.1-flash-lite"];

const GEMINI_MODELS_URL = "https://generativelanguage.googleapis.com/v1beta/models";

// Which models this key can actually see (the listing the key test reads),
// mined for a stand-in when chat answers 404/410 for the chosen model.
// Catalog models first — the confirmed free-tier ones — then the first
// listed Flash model. Any failure yields undefined and the original error
// stands; the 403 project refusals never reach this code.
async function discoverGeminiModel(
  apiKey: string,
  failed: string,
  signal?: AbortSignal,
): Promise<string | undefined> {
  try {
    const response = await fetch(GEMINI_MODELS_URL, {
      method: "GET",
      headers: { "x-goog-api-key": apiKey },
      signal,
    });
    if (!response.ok) return undefined;
    const parsed = await response.json().catch(() => null);
    const listed: string[] = (Array.isArray(parsed?.models) ? parsed.models : [])
      .map((m: any) => (typeof m?.name === "string" ? m.name.replace(/^models\//, "") : undefined))
      .filter((id: unknown): id is string => typeof id === "string" && id.length > 0);
    const pool = listed.filter((id) => id !== failed && id.startsWith("gemini-"));
    for (const id of GEMINI_MODELS) {
      if (pool.includes(id)) return id;
    }
    return pool.find((id) => /flash/i.test(id)) ?? pool[0];
  } catch {
    return undefined;
  }
}


export class GeminiProvider implements AIProvider {
  name = "gemini";

  listModels(): string[] {
    // gemini-3.5-flash and gemini-pro-latest were never real model IDs on Google's
    // current catalog (checked against ai.google.dev/gemini-api/docs/models on
    // 2026-10-17 — neither appears anywhere on the page, under any generation).
    // Only gemini-3.1-flash-lite (also in this list) was actually real and live.
    // Replaced with gemini-3.6-flash and gemini-3.8-flash, both confirmed present
    // on that same page AND confirmed free-tier (ai.google.dev/gemini-api/docs/
    // pricing lists "Free of charge" for both, unlike e.g. gemini-3.1-pro-preview
    // which is paid-only) — matching this app's "FREE" badge on every option here.
    return [...GEMINI_MODELS];
  }

  async *streamSolution(options: AIRequestOptions): AsyncGenerator<string> {
    let {
      base64Image,
      mimeType = "image/png",
      prompt,
      messages = [],
      model,
      apiKey,
      maxTokens = 4096,
      signal,
    } = options;

    // Clean model name
    model = model.trim().replace(/\s+/g, "");

    // Strip data URL prefix if present
    const imageData = base64Image?.includes(",")
      ? base64Image.split(",")[1]
      : base64Image;

    const contents: any[] = [];

    // Map previous messages
    for (const msg of messages) {
      contents.push({
        role: msg.role === "assistant" ? "model" : "user",
        parts: [{ text: msg.content }],
      });
    }

    // Append new prompt + image
    const parts: any[] = [];
    if (imageData) {
      parts.push({
        inline_data: {
          mime_type: mimeType,
          data: imageData,
        },
      });
    }
    parts.push({ text: prompt });

    contents.push({
      role: "user",
      parts,
    });

    // One attempt with one model: send (with the 400 step-downs below) and
    // stream the answer. A 404/410 from Google names the model id itself as
    // wrong or retired; the caller answers that by asking the listing for
    // another model and trying once more.
    const attempt = async function* (forModel: string): AsyncGenerator<string> {
      // Passing the key via `?key=` query param returns
      // "401 ACCESS_TOKEN_TYPE_UNSUPPORTED" for the newer "AQ."-prefixed Auth
      // Keys that Google AI Studio now issues by default (legacy "AIza"
      // Standard keys are being phased out entirely by Sept 2026). The
      // `x-goog-api-key` header is Google's current documented method and
      // works with both key formats.
      const url = `https://generativelanguage.googleapis.com/v1beta/models/${forModel}:streamGenerateContent?alt=sse`;

      const thinking = thinkingConfigFor(forModel);
      const generationConfig: Record<string, unknown> = {
        maxOutputTokens: maxTokens,
        temperature: 0.4,
        topP: 0.95,
        topK: 40,
        ...(thinking ? { thinkingConfig: thinking } : {}),
      };
      const body = { contents, generationConfig };

      const send = async () => {
        try {
          return await fetch(url, {
            method: "POST",
            headers: { "Content-Type": "application/json", "x-goog-api-key": apiKey },
            body: JSON.stringify(body),
            signal,
          });
        } catch (err) {
          throw toTransportError(err, "Gemini");
        }
      };

      let response = await send();

      // A model variant that rejects the thinking config — or, on the newest
      // models, the deprecated sampling parameters — must not break the
      // answer: step down and retry. Google's 400 for a refused
      // thinkingBudget does not name the field ("Request contains an invalid
      // argument"), so this keys on the status alone; a 400 from something
      // else simply fails again below after one extra round-trip.
      if (response.status === 400 && thinking) {
        delete generationConfig.thinkingConfig;
        response = await send();
      }
      if (response.status === 400) {
        for (const key of ["temperature", "topP", "topK"]) delete generationConfig[key];
        response = await send();
      }

      if (!response.ok) {
        const err = await response
          .json()
          .catch(() => ({ error: { message: response.statusText } }));
        const rawMessage = err.error?.message || response.statusText;
        // 429 covers both a real per-day quota AND a much more common per-minute
        // rate limit on the free tier — Google's own message doesn't always make
        // that distinction obvious, and users were reading any 429 as "I'm out
        // for the day" even when it clears in under a minute. Surface which kind
        // this actually looks like instead of passing the raw text through as-is.
        if (response.status === 429) {
          const isDaily = /per[\s-]?day|daily|PerDay/i.test(rawMessage);
          throw new ApiError(
            isDaily
              ? `Gemini free-tier DAILY quota reached for this key. It resets at midnight Pacific Time — another provider answers in the meantime. (${rawMessage})`
              : `Gemini rate limit hit (too many requests in a short time — this is usually per-MINUTE, not per-day). Wait ~30-60s and try again. (${rawMessage})`,
            429,
            "gemini",
          );
        }
        throw new ApiError(`Gemini API error: ${rawMessage}`, response.status, "gemini");
      }

      // One SSE line → the answer text in it. A chunk can carry several
      // parts; thought parts are the model's reasoning, never the answer,
      // and are skipped — taking only parts[0] (as this used to) could
      // yield a thought as if it were the reply.
      const textsOf = (line: string): string[] => {
        try {
          const data = JSON.parse(line.slice(6));
          const parts = data.candidates?.[0]?.content?.parts;
          if (!Array.isArray(parts)) return [];
          return parts
            .filter((part) => part && !part.thought && typeof part.text === "string" && part.text.length > 0)
            .map((part) => part.text as string);
        } catch {
          return [];
        }
      };

      const think = new ThinkFilter();
      const reader = response.body!.getReader();
      const decoder = new TextDecoder();
      let buffer = "";

      while (true) {
        const { done, value } = await reader.read();
        if (done) break;

        buffer += decoder.decode(value, { stream: true });
        const lines = buffer.split("\n");
        buffer = lines.pop() || "";

        for (const line of lines) {
          if (line.startsWith("data: ")) {
            for (const text of textsOf(line)) {
              const clean = think.push(text);
              if (clean) yield clean;
            }
          }
        }
      }

      // Process remaining buffer
      if (buffer.startsWith("data: ")) {
        for (const text of textsOf(buffer)) {
          const clean = think.push(text);
          if (clean) yield clean;
        }
      }

      const tail = think.flush();
      if (tail) yield tail;
    };

    try {
      yield* attempt(model);
    } catch (error) {
      // Only a missing/retired model id is worth a second try, against a
      // model from this key's own listing. A 403 (the project itself is
      // refused — free tier not enabled, verification, billing) is not
      // cured by any model choice and keeps its full message.
      const status = error instanceof ApiError ? error.status : undefined;
      if (status !== 404 && status !== 410) throw error;
      const other = await discoverGeminiModel(apiKey, model, signal);
      if (!other) throw error;
      yield* attempt(other);
    }
  }
}
