import { GeminiProvider } from "./gemini";
import { GroqProvider } from "./groq";
import { OpenRouterProvider } from "./openrouter";
import { NvidiaProvider } from "./nvidia";
import { OpenAIProvider } from "./openai";
import { AnthropicProvider } from "./anthropic";
import { GrokProvider } from "./grok";
import { RequestyProvider } from "./requesty";
import { CohereProvider } from "./cohere";
import { HuggingFaceProvider } from "./huggingface";
import type { AIProvider, AIRequestOptions, ProviderName } from "./types";
import { isRateLimitError, apiErrorStatus } from "./types";
import { failureFingerprint, isStickyStatus, isUnhealthy, markUnhealthy } from "./health";
import { freshSpeed, getModelSpeed, pickFastestGood, providerSpeed, type ModelSpeed } from "./speed";
import { MODEL_QUALITY } from "./catalog";

export type { ProviderName } from "./types";

const providers: Record<ProviderName, AIProvider> = {
  groq:        new GroqProvider(),
  gemini:      new GeminiProvider(),
  openrouter:  new OpenRouterProvider(),
  nvidia:      new NvidiaProvider(),
  requesty:   new RequestyProvider(),
  cohere:      new CohereProvider(),
  huggingface: new HuggingFaceProvider(),
  openai:      new OpenAIProvider(),
  anthropic:   new AnthropicProvider(),
  grok:        new GrokProvider(),
};

export function getProvider(name: ProviderName): AIProvider {
  const provider = providers[name];
  if (!provider) {
    throw new Error(`Unknown AI provider "${name}" — no implementation is registered for it.`);
  }
  return provider;
}

export function getAllProviders(): Record<ProviderName, AIProvider> {
  return providers;
}

// Fixed preference order for auto-fallback — free/generous-tier providers
// first, since that's who most users have configured and who's most likely
// to actually be hit for quota.
const FALLBACK_ORDER: ProviderName[] = ["gemini", "groq", "openrouter", "nvidia", "requesty", "cohere", "huggingface", "openai", "anthropic", "grok"];
// Groq, NVIDIA, Requesty, Cohere and Hugging Face have no vision-capable model in our
// catalogs — all five already degrade gracefully (see groq.ts, nvidia.ts,
// requesty.ts, cohere.ts, huggingface.ts) rather than erroring, but falling back
// to a screenshot-blind provider for a Screen Analysis answer is a worse
// answer than falling back to one that can actually see the image. For a
// request that carries an image, every provider that CAN see it is tried
// before any that cannot.
const VISION_INCAPABLE: ReadonlySet<ProviderName> = new Set(["groq", "nvidia", "requesty", "cohere", "huggingface"]);

/** Which provider and model a request was actually handed to. */
export interface AttemptInfo {
  provider: ProviderName;
  model: string;
  /** 0 for the chosen provider, 1+ for each stand-in after it. */
  attempt: number;
}

export interface FallbackEvent {
  from: ProviderName;
  to: ProviderName;
  // "vision": the chosen provider has no vision model at all, so a screenshot
  // was rerouted to one that can actually see it, BEFORE any request was even
  // sent. "quota": the provider that was tried hit a 429. "error": any other
  // failure (server error, bad key, model gone, network, timeout).
  reason: "vision" | "quota" | "error";
  // The failure that caused the switch (absent for a vision reroute).
  message?: string;
  status?: number;
}

/** Thrown when every candidate failed. The first line is the first failure —
 *  the root cause the user actually needs to see — and the rest are listed
 *  after it. */
export class AllProvidersFailedError extends Error {
  readonly failures: { name: ProviderName; message: string; status?: number }[];

  constructor(failures: { name: ProviderName; message: string; status?: number }[], onlyOneConfigured: boolean) {
    const first = failures[0];
    const others = failures.slice(1).map((f) => `${f.name}: ${oneLine(f.message)}`);
    const lines = [first.message];
    if (others.length) lines.push(`Also tried — ${others.join(" · ")}`);
    if (onlyOneConfigured) {
      lines.push("No other provider is configured — add a second API key in Settings to enable automatic fallback.");
    }
    super(lines.join("\n"));
    this.name = "AllProvidersFailedError";
    this.failures = failures;
  }
}

function oneLine(text: string): string {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > 140 ? `${flat.slice(0, 139)}…` : flat;
}

/** Short, key-free description of a failure for the switch notice. */
export function describeFailure(event: FallbackEvent): string {
  const label = event.from.charAt(0).toUpperCase() + event.from.slice(1);
  if (event.reason === "quota") return `${label} hit a rate limit`;
  if (event.status === 0) return `${label} could not be reached`;
  if (event.status) {
    const base = `${label} error ${event.status}`;
    // 402 (out of credits), 403 (the key or its project is refused) and
    // 410 (the model has retired) are the failures the user has to act
    // on, and the provider's own words are the only clue which act:
    // Hugging Face's empty credit balance, Google's free-tier refusal,
    // NVIDIA's end-of-life date. Show them; every other status stays short.
    if ((event.status === 402 || event.status === 403 || event.status === 410) && event.message) {
      return `${base} — ${oneLine(event.message)}`;
    }
    return base;
  }
  return `${label} failed`;
}

/**
 * Streams from `primaryName` and, when that provider cannot answer, from the
 * next provider the user has already configured a key for.
 *
 * A different provider answers in exactly two situations:
 *
 * 1. VISION RESCUE — Groq, NVIDIA, Requesty, Cohere and Hugging Face have no
 *    vision-capable model at all.
 *    Asking one of them to look at a screenshot isn't an error it can fail
 *    loudly on: each of them quietly tells the model "you can't see images,"
 *    and the model dutifully answers "I can't view the screenshot, please
 *    describe it" — a real, successfully-streamed response that no catch-based
 *    retry ever triggers on, since nothing threw. When the request carries an
 *    image, every configured provider that can see is tried before any that
 *    cannot. This runs regardless of the auto-switch setting, since it isn't
 *    an error workaround: it is the only way Screen Analysis can function at
 *    all with a screenshot-blind provider.
 *
 * 2. ERROR FALLBACK — any failure before the first token (rate limit, server
 *    error, bad key, model gone, network, timeout) moves to the next
 *    configured provider, when the auto-switch setting is on. Two things are
 *    never retried elsewhere: a failure after text has already been shown
 *    (restarting would duplicate what is on screen) and a cancel by the user
 *    (`options.userSignal`).
 *
 * Neither ever touches settings.activeProvider: both are one-off substitutions
 * for this single answer only, so the next question still tries the user's
 * actual chosen provider first. Every switch is reported through onFallback
 * the moment the next provider is chosen, so the UI can tell the user what
 * happened instead of hiding it — this is deliberately not the "silent Groq
 * fallback" bug (fixed in v3.4.0), which substituted providers silently.
 *
 * A provider that failed with 401, 403 or 404 is remembered as unhealthy for
 * ten minutes (see health.ts) and sorted behind the healthy ones, so later
 * answers go straight to a provider that works.
 */
/**
 * The model a provider answers with when it stands in for the chosen one.
 *
 * That used to be its first listed model, whatever had been measured. It is
 * now the provider's fastest measured standard-quality model (the same rule
 * as the default for the chosen provider), as long as the measurement is
 * recent: a model that was fast weeks ago may have been retired since, and a
 * stand-in must not be sent to a dead model on the strength of an old number.
 * Without a fresh measurement, or for a request that carries a screenshot —
 * where only the first listed model is known to accept images — the first
 * listed model is used, exactly as before.
 */
export function standInModel(
  name: ProviderName,
  modelSpeed?: ModelSpeed,
  modelSpeedAt?: Record<string, number>,
  hasImage = false,
): string {
  const models = getProvider(name).listModels();
  if (hasImage || !modelSpeed) return models[0];
  return pickFastestGood(name, models, freshSpeed(modelSpeed, modelSpeedAt), MODEL_QUALITY[name]) ?? models[0];
}

/**
 * The order providers are tried in for one request: the chosen provider first,
 * then — if auto-switch is on — every other configured provider, with a
 * screenshot-capable provider always ahead of a blind one and a provider that
 * recently failed with a sticky status (401/403/404) moved to the back.
 *
 * Among the stand-ins, the measured first-token time decides the order:
 * the fastest configured provider answers first. The number used is the one
 * measured for the model the stand-in would actually use (see standInModel),
 * then — if that model has not been measured — the fastest measured model the
 * provider still lists; a provider with no measurement at all goes after the
 * measured ones and keeps the default order. Speed never overrides health,
 * vision or the user's own choice of provider.
 */
/**
 * The model the chosen provider answers with: the user's chosen model when
 * the provider still lists it, its stand-in model when it does not. A saved
 * setting can name a model the catalog has since retired — the store's
 * migrations only know the dead IDs they name — and asking anyway would
 * fail every answer (and mark the provider unhealthy for ten minutes) until
 * the user happened to re-pick the model in settings. So the answer path
 * refuses to ask a provider for a model it no longer lists.
 */
export function primaryModel(
  name: ProviderName,
  chosen: string,
  modelSpeed?: ModelSpeed,
  modelSpeedAt?: Record<string, number>,
  hasImage = false,
): string {
  const models = getProvider(name).listModels();
  return models.includes(chosen) ? chosen : standInModel(name, modelSpeed, modelSpeedAt, hasImage);
}

export function candidateOrder(
  primaryName: ProviderName,
  options: AIRequestOptions,
  apiKeys: Record<string, string>,
  enabled: boolean,
  modelSpeed?: ModelSpeed,
  modelSpeedAt?: Record<string, number>,
): ProviderName[] {
  const hasImage = !!options.base64Image;
  const isConfigured = (name: ProviderName) => !!apiKeys[name]?.trim();
  const standIn = (name: ProviderName) => standInModel(name, modelSpeed, modelSpeedAt, hasImage);

  // The chosen provider first; then, if auto-switch is on, every other
  // configured provider. With auto-switch off the only exception is the
  // vision rescue below.
  const others = FALLBACK_ORDER.filter((name) => name !== primaryName && isConfigured(name));
  // Measured first-token time decides the order among the stand-ins; a
  // provider without a measurement goes after the measured ones. The sort is
  // stable, so equal (or missing) times keep the default order.
  if (modelSpeed) {
    const speedOf = (name: ProviderName) =>
      getModelSpeed(modelSpeed, name, standIn(name))
      ?? providerSpeed(modelSpeed, name, getProvider(name).listModels())
      ?? Number.MAX_SAFE_INTEGER;
    others.sort((a, b) => speedOf(a) - speedOf(b));
  }
  let candidates: ProviderName[] = [primaryName];
  if (enabled) {
    candidates.push(...others);
  } else if (hasImage && VISION_INCAPABLE.has(primaryName)) {
    candidates.push(...others.filter((name) => !VISION_INCAPABLE.has(name)));
  }
  if (hasImage) {
    // Every provider that can see the screenshot goes before every provider
    // that cannot. The chosen provider keeps its place at the head of its own
    // group, so it is still first whenever it can see.
    const vision = candidates.filter((name) => !VISION_INCAPABLE.has(name));
    const blind = candidates.filter((name) => VISION_INCAPABLE.has(name));
    candidates = [...vision, ...blind];
  }
  // Unhealthy providers go last rather than being dropped: the next answers
  // no longer pay their doomed request first, but they remain a last resort
  // when nothing else answers.
  if (candidates.length > 1) {
    const fingerprint = (name: ProviderName) => {
      const model = name === primaryName
        ? primaryModel(name, options.model, modelSpeed, modelSpeedAt, hasImage)
        : standIn(name);
      return failureFingerprint(apiKeys[name] ?? "", model);
    };
    const healthy = candidates.filter((name) => !isUnhealthy(name, fingerprint(name)));
    const sick = candidates.filter((name) => isUnhealthy(name, fingerprint(name)));
    candidates = [...healthy, ...sick];
  }
  return candidates;
}

export async function* streamWithFallback(
  primaryName: ProviderName,
  options: AIRequestOptions,
  apiKeys: Record<string, string>,
  enabled: boolean,
  onFallback?: (event: FallbackEvent) => void,
  /** Measured first-token time per model in ms, keyed "provider:model"
   * Stand-ins without a measurement keep the default order. */
  modelSpeed?: ModelSpeed,
  /** Called for every provider a request is handed to, before it is sent. */
  onAttempt?: (info: AttemptInfo) => void,
  /** When each "provider:model" was measured (epoch ms) — see standInModel. */
  modelSpeedAt?: Record<string, number>,
): AsyncGenerator<string> {
  const hasImage = !!options.base64Image;
  const candidates = candidateOrder(primaryName, options, apiKeys, enabled, modelSpeed, modelSpeedAt);
  const configuredCount = candidates.length;

  // A vision reroute is announced before the first request goes out.
  if (hasImage && VISION_INCAPABLE.has(primaryName) && candidates[0] !== primaryName) {
    onFallback?.({ from: primaryName, to: candidates[0], reason: "vision" });
  }

  const failures: { name: ProviderName; message: string; status?: number }[] = [];

  for (let i = 0; i < candidates.length; i++) {
    const name = candidates[i];
    const provider = getProvider(name);
    // The primary keeps the user's chosen model (see primaryModel for the
    // one case it does not: a model the catalog no longer lists); anyone
    // else standing in for it has no "chosen" model for this session, so it
    // answers with its own
    // fastest recently measured standard-quality model, or its first listed
    // model when there is none (see standInModel). Checked by NAME, not index
    // 0, since a vision reroute can push the true primary to a later position.
    const isPrimary = name === primaryName;
    const model = isPrimary
      ? primaryModel(name, options.model, modelSpeed, modelSpeedAt, hasImage)
      : standInModel(name, modelSpeed, modelSpeedAt, hasImage);
    let yieldedAny = false;
    onAttempt?.({ provider: name, model, attempt: i });
    try {
      const stream = provider.streamSolution({ ...options, apiKey: apiKeys[name], model });
      for await (const chunk of stream) {
        yieldedAny = true;
        yield chunk;
      }
      return; // answered
    } catch (err) {
      // Text is already on screen: restarting elsewhere would duplicate it.
      if (yieldedAny) throw err;
      // The user stopped this answer (Stop, a new question, a tab change):
      // nothing else should answer in their place.
      if (options.userSignal?.aborted) throw err;

      const message = err instanceof Error ? err.message : String(err);
      const status = apiErrorStatus(err);
      failures.push({ name, message, status });
      if (isStickyStatus(status)) {
        markUnhealthy(name, failureFingerprint(apiKeys[name] ?? "", model));
      }

      const next = candidates[i + 1];
      if (!next) {
        throw new AllProvidersFailedError(failures, configuredCount === 1);
      }
      onFallback?.({
        from: name,
        to: next,
        reason: isRateLimitError(err) ? "quota" : "error",
        message,
        status,
      });
    }
  }
}

export interface HedgeOptions {
  onFallback?: (event: FallbackEvent) => void;
  modelSpeed?: ModelSpeed;
  /** When each "provider:model" was measured (epoch ms) — see standInModel. */
  modelSpeedAt?: Record<string, number>;
  onAttempt?: (info: AttemptInfo) => void;
  /** Start a second request when no first token has arrived after this many
   *  milliseconds. Default 3000. */
  hedgeAfterMs?: number;
  /** A second request was started. */
  onHedge?: (info: AttemptInfo) => void;
  /** The request that produced the first token won; the other was aborted. */
  onWinner?: (info: AttemptInfo & { hedged: boolean }) => void;
}

type RaceItem = { racer: 0 | 1; value?: string; error?: unknown; done?: boolean };

function combineSignals(a: AbortSignal | undefined, b: AbortSignal): AbortSignal {
  return a ? AbortSignal.any([a, b]) : b;
}

/**
 * Caps the wait when the chosen provider is slow.
 *
 * The normal request goes out through streamWithFallback. If no first token
 * has arrived after `hedgeAfterMs` (3 s by default), a second, identical
 * request is started — to the next provider in the candidate order when one is
 * configured, otherwise to the same provider — and whichever produces a token
 * first wins; the other is aborted at that moment. Text from the loser is
 * never shown, so an answer can never contain two interleaved texts.
 *
 * A failure is not hedged: once the first request has failed, the fallback
 * chain is already doing the retrying and a second racer would only double the
 * load. Only the caller decides where hedging applies (live and screen
 * answers, never chat or follow-ups).
 */
export async function* streamWithHedge(
  primaryName: ProviderName,
  options: AIRequestOptions,
  apiKeys: Record<string, string>,
  enabled: boolean,
  cfg: HedgeOptions = {},
): AsyncGenerator<string> {
  const hedgeAfterMs = cfg.hedgeAfterMs ?? 3000;
  const order = candidateOrder(primaryName, options, apiKeys, enabled, cfg.modelSpeed, cfg.modelSpeedAt);
  // The next provider that can actually take this request — a screenshot is
  // never hedged to a provider that cannot see it. When nothing else qualifies
  // the hedge repeats whatever the first request is using.
  const canTake = (name: ProviderName) => !options.base64Image || !VISION_INCAPABLE.has(name);
  const hedgeName: ProviderName = order.slice(1).find(canTake) ?? order[0] ?? primaryName;
  const hedgeModel = hedgeName === primaryName
    ? primaryModel(hedgeName, options.model, cfg.modelSpeed, cfg.modelSpeedAt, !!options.base64Image)
    : standInModel(hedgeName, cfg.modelSpeed, cfg.modelSpeedAt, !!options.base64Image);

  const ctrlA = new AbortController();
  const ctrlB = new AbortController();

  const queue: RaceItem[] = [];
  let wake: (() => void) | null = null;
  const push = (item: RaceItem) => {
    queue.push(item);
    const w = wake;
    wake = null;
    w?.();
  };

  let winner: -1 | 0 | 1 = -1;
  const finished: [boolean, boolean] = [false, false];
  let startedB = false;
  let firstError: unknown = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  // The latest attempt of racer A, so the winner report knows what A was on.
  let attemptA: AttemptInfo = {
    provider: primaryName,
    model: primaryModel(primaryName, options.model, cfg.modelSpeed, cfg.modelSpeedAt, !!options.base64Image),
    attempt: 0,
  };

  const stopTimer = () => {
    if (timer) { clearTimeout(timer); timer = null; }
  };

  const startB = () => {
    if (startedB || finished[0] || winner !== -1) return;
    startedB = true;
    const info: AttemptInfo = { provider: hedgeName, model: hedgeModel, attempt: 1 };
    cfg.onHedge?.(info);
    void pump(1);
  };

  const pump = (r: 0 | 1): Promise<void> => {
    const stream = r === 0
      ? streamWithFallback(
          primaryName,
          {
            ...options,
            signal: combineSignals(options.signal, ctrlA.signal),
            // Aborting the loser must not make its chain fall back elsewhere.
            userSignal: combineSignals(options.userSignal, ctrlA.signal),
          },
          apiKeys,
          enabled,
          (event) => {
            // A failure is a fallback, not a hedge. (A vision reroute is not a
            // failure — it happens before anything is sent.)
            if (event.reason !== "vision") stopTimer();
            cfg.onFallback?.(event);
          },
          cfg.modelSpeed,
          (info) => { attemptA = info; cfg.onAttempt?.(info); },
        )
      : getProvider(hedgeName).streamSolution({
          ...options,
          apiKey: apiKeys[hedgeName],
          model: hedgeModel,
          signal: combineSignals(options.signal, ctrlB.signal),
        });
    return (async () => {
      try {
        for await (const chunk of stream) push({ racer: r, value: chunk });
        finished[r] = true;
        push({ racer: r, done: true });
      } catch (err) {
        finished[r] = true;
        push({ racer: r, error: err });
      }
    })();
  };

  timer = setTimeout(startB, hedgeAfterMs);
  void pump(0);

  try {
    for (;;) {
      while (queue.length === 0) {
        await new Promise<void>((resolve) => { wake = resolve; });
      }
      const item = queue.shift()!;
      const r = item.racer;
      // Once one racer has won, anything from the other is discarded.
      if (winner !== -1 && r !== winner) continue;

      if (item.error !== undefined) {
        // The racer that was already answering failed: that is the real error,
        // and nothing else may take over an answer that has started.
        if (winner === r) throw item.error;
        if (r === 0 && firstError === null) firstError = item.error;
        if (!startedB) {
          // Failed before any token and before the hedge: the fallback chain
          // has already exhausted its options, so this is the real error.
          stopTimer();
          throw item.error;
        }
        if (finished[0] && finished[1]) throw firstError ?? item.error;
        continue;
      }

      if (item.done) {
        if (winner === r) return;
        // A racer that ends without a token: the other one may still answer.
        if (!startedB || (finished[0] && finished[1])) {
          if (firstError !== null) throw firstError;
          return;
        }
        continue;
      }

      if (winner === -1) {
        winner = r;
        stopTimer();
        (r === 0 ? ctrlB : ctrlA).abort();
        cfg.onWinner?.(r === 0 ? { ...attemptA, hedged: startedB } : { provider: hedgeName, model: hedgeModel, attempt: 1, hedged: true });
      }
      yield item.value!;
    }
  } finally {
    stopTimer();
    ctrlA.abort();
    ctrlB.abort();
  }
}

// Opens (and keeps warm) the HTTPS connection to a provider so the first real
// request doesn't also pay DNS + TCP + TLS — ~0.2s on a good network, several
// times that on a slow one. no-cors: only the connection matters, the opaque
// response is ignored, and any failure is irrelevant.
const WARM_HOSTS: Record<ProviderName, string> = {
  gemini:     "https://generativelanguage.googleapis.com/",
  groq:       "https://api.groq.com/",
  openai:     "https://api.openai.com/",
  anthropic:  "https://api.anthropic.com/",
  openrouter: "https://openrouter.ai/",
  nvidia:     "https://integrate.api.nvidia.com/",
  requesty:  "https://router.requesty.ai/",
  cohere:     "https://api.cohere.ai/",
  huggingface: "https://router.huggingface.co/",
  grok:       "https://api.x.ai/",
};

export function warmProviderConnection(name: ProviderName): void {
  const url = WARM_HOSTS[name];
  if (!url || typeof fetch === "undefined") return;
  fetch(url, { method: "HEAD", mode: "no-cors", cache: "no-store" }).catch(() => {});
}

export { providers };
