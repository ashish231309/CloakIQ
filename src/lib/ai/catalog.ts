import type { ProviderName } from "./types";

// Editorial quality tier per model — the one table both the setup wizard and
// Settings read (it used to live inline in pages/ApiSetupPage.tsx, where the
// fallback chain in lib/ai could not see it).
//
//   1 = lite / tiny   — fast, but too weak to be the default for an interview answer
//   2 = standard      — the tier the "fastest good" default is chosen from
//   3 = flagship or a router ("Auto") — the slowest tier, never the default
//
// A model that is not listed counts as standard (2). The table is a judgement
// call, not a measurement; speed always comes from a real timing (see
// measure.ts), never from this file.

export type ModelQuality = 1 | 2 | 3;

export const MODEL_QUALITY: Record<ProviderName, Record<string, ModelQuality>> = {
  groq: {
    "openai/gpt-oss-120b": 2,
    "openai/gpt-oss-20b": 2,
  },
  gemini: {
    "gemini-3.6-flash": 2,
    "gemini-3.8-flash": 2,
    "gemini-3.1-flash-lite": 1,
  },
  openrouter: {
    "openrouter/auto": 3,
    "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free": 1,
    "cohere/north-mini-code:free": 1,
    "liquid/lfm-2.5-2.6b:free": 1,
    "poolside/laguna-xs-2.1:free": 1,
    "thinkingmachines/inkling-small:free": 1,
  },
  // NVIDIA's three models are all standard general models.
  nvidia: {},
  // Requesty's free models are all standard general models.
  requesty: {},
  cohere: {
    "north-mini-code-1-0": 1,
  },
  // Hugging Face's router models are all standard general models.
  huggingface: {},
  openai: {
    "gpt-5.6-sol": 3,
    "gpt-5.6-terra": 2,
    "gpt-5.6-luna": 2,
    "gpt-4o": 1,
  },
  anthropic: {
    "claude-sonnet-5": 2,
    "claude-opus-5": 3,
    "claude-haiku-4-5-20251001": 2,
    "claude-sonnet-5-5": 2,
  },
  grok: {
    "grok-4.6": 3,
    "grok-4.5": 2,
    "grok-4.3": 2,
  },
};
