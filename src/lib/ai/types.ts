export type ProviderName = "groq" | "gemini" | "openrouter" | "nvidia" | "requesty" | "cohere" | "huggingface" | "openai" | "anthropic" | "grok";

export interface AIMessage {
  role: "user" | "assistant";
  content: string;
}

export interface AIRequestOptions {
  base64Image?: string;
  mimeType?: string;
  prompt: string;
  messages?: { role: "user" | "assistant"; content: string }[];
  model: string;
  apiKey: string;
  maxTokens?: number;
  // Previously nothing in the AI-call chain ever had a timeout or abort path
  // that actually reached the real network call — Home.tsx's AbortController
  // only flipped a flag the renderer's own for-await loop polled between
  // chunks, so a stalled connection (degraded network mid-meeting) left
  // isStreaming stuck true forever with no error. Providers now pass this
  // straight into fetch()'s `signal` option.
  signal?: AbortSignal;
  // The caller's own abort signal, when there is one (the user pressed Stop,
  // asked a new question, or switched tabs). `signal` above is usually a
  // composition of this signal and a timeout, and an aborted fetch cannot say
  // which of the two fired — so the fallback chain looks at this one to tell a
  // user cancel (never retried elsewhere) from a timeout (retried).
  userSignal?: AbortSignal;
  // Reasoning effort for models that think before answering (Groq's gpt-oss
  // family). "low" for live answers, "medium" for screen analysis and chat.
  // Providers whose models don't support it ignore this.
  reasoningEffort?: "low" | "medium" | "high";
}

export interface AIProvider {
  name: string;
  streamSolution(options: AIRequestOptions): AsyncGenerator<string>;
  listModels(): string[];
}

/**
 * A provider failure with its HTTP status attached, so the fallback chain can
 * tell a bad key (401/403) or a missing model (404) — which will still be
 * wrong ten minutes from now — from a quota (429) or server (5xx) error, which
 * usually clears on its own. `status` is 0 for a transport failure (DNS, TCP,
 * TLS, offline) where no HTTP response was ever received.
 *
 * The message is always the sanitised, user-safe text the providers already
 * build — never a raw response body and never a key.
 */
export class ApiError extends Error {
  readonly status: number;
  readonly provider: string;
  readonly isRateLimit: boolean;

  constructor(message: string, status: number, provider: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.provider = provider;
    this.isRateLimit = status === 429;
  }
}

/** Marks an error as a rate-limit/quota response (HTTP 429). Thin wrapper kept
 *  for the call sites that already used it. */
export function rateLimitError(message: string, status = 429, provider = ""): Error {
  return new ApiError(message, status, provider);
}

export function isRateLimitError(err: unknown): boolean {
  return !!(err && typeof err === "object" && (err as { isRateLimit?: unknown }).isRateLimit === true);
}

/** The HTTP status behind an error, or undefined when it is not an ApiError. */
export function apiErrorStatus(err: unknown): number | undefined {
  return err instanceof ApiError ? err.status : undefined;
}

/** True for the errors `fetch` throws when a request is aborted — by the user
 *  (AbortError) or by a timeout signal (TimeoutError). */
export function isAbortError(err: unknown): boolean {
  const name = (err as { name?: unknown } | null | undefined)?.name;
  return name === "AbortError" || name === "TimeoutError";
}

/**
 * Turns a thrown `fetch` failure into an ApiError with status 0, so a network
 * outage is an ordinary, retryable-elsewhere failure. Aborts are passed
 * through untouched: the fallback chain needs to see them as aborts.
 */
export function toTransportError(err: unknown, providerLabel: string): unknown {
  if (isAbortError(err)) return err;
  if (err instanceof ApiError) return err;
  const detail = err instanceof Error ? err.message : String(err);
  return new ApiError(
    detail && detail !== "Failed to fetch"
      ? `${providerLabel} could not be reached: ${detail}`
      : `${providerLabel} could not be reached — check your internet connection.`,
    0,
    providerLabel,
  );
}

// nvidia.ts and anthropic.ts (both proxied through the main process, since
// neither vendor allows direct browser-origin calls) used to throw the raw,
// unparsed HTTP response body straight into the user-facing error banner —
// up to 300 characters of whatever backend JSON/diagnostic text the vendor's
// gateway happened to emit, unlike every fetch-based provider here which
// parses `.error.message` out of a clean JSON error body. This extracts the
// same kind of clean message when possible, falling back to a short generic
// one instead of ever surfacing raw response text.
export function extractApiErrorMessage(rawBody: string, providerLabel: string, status: number): string {
  try {
    const parsed = JSON.parse(rawBody);
    const msg = parsed?.error?.message || parsed?.error?.type || parsed?.message || parsed?.detail;
    if (typeof msg === "string" && msg.trim()) return `${providerLabel} API error: ${msg}`;
  } catch {
    /* not JSON — fall through to generic message */
  }
  return `${providerLabel} API error (status ${status})`;
}
