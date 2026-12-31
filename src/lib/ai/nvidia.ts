import type { AIProvider, AIRequestOptions } from "./types";
import { ApiError, toTransportError, extractApiErrorMessage } from "./types";
import { stripThink } from "./thinkFilter";

export const NVIDIA_MODELS = [
  // Every ID from the previous list failed at chat time while passing the
  // key test: /v1/models lists models that then refuse chat completions
  // ("Function not found for account", checked live 2026-10-24), so a green
  // key test says nothing about any model answering.
  // nvidia/llama-3.1-nemotron-70b-instruct (was the default): listed, chat
  // 404. mistralai/mixtral-8x22b-v0.1: listed, never confirmed callable
  // (its -instruct- sibling answers 410 end-of-life). deepseek-ai/
  // deepseek-v4.1-flash: listed, no answer within 150 s in the same probe.
  // Before those, three more IDs had EOL'd outright (410):
  // nemotron-super-49b-v1.5 and llama-3.3-70b-instruct on 2026-08-26,
  // mixtral-8x7b-instruct-v0.1 on 2026-07-27. openai/gpt-oss-20b answered
  // in the probe below but its free endpoint was retired on 2026-11-18 —
  // it answers 410 end-of-life now, which is the error this catalog swap
  // fixes; google/gemma-4-31b-it is on the December 2026 Free Endpoint
  // catalog instead.
  // The three below each answered a live chat request (HTTP 200) in that
  // 2026-10-24 probe. NIM still stalls intermittently on free keys; the
  // proxy's 30 s timeout plus provider fallback cover a stall.
  { id: "google/gemma-4-31b-it", name: "Gemma 4 31B" },
  { id: "z-ai/glm-5.3-flash", name: "GLM 5.3 Flash" },
  { id: "nvidia/nemotron-3.5-lightning-30b-a3b", name: "Nemotron 3.5 Lightning 30B" },
];

// The account's own models listing (the same read the key test makes),
// mined for a replacement when the chosen model answers 404/410. Catalog
// models the account actually lists come first — they are the ones
// confirmed callable — then the first listed chat model that is not an
// embedding/rerank model. Any failure (no listing, no candidate) yields
// undefined and the original error stands.
async function discoverNvidiaModel(apiKey: string, failed: string): Promise<string | undefined> {
  try {
    const result = await window.cloakiq.nvidiaTestKey?.(apiKey);
    if (!result?.ok) return undefined;
    const parsed = JSON.parse(result.data);
    const listed: string[] = (Array.isArray(parsed?.data) ? parsed.data : [])
      .map((m: any) => m?.id)
      .filter((id: unknown): id is string => typeof id === "string" && id.length > 0);
    for (const m of NVIDIA_MODELS) {
      if (m.id !== failed && listed.includes(m.id)) return m.id;
    }
    return listed.find((id) => id !== failed && !/embed|rerank/i.test(id));
  } catch {
    return undefined;
  }
}


export class NvidiaProvider implements AIProvider {
  name = "NVIDIA";

  async *streamSolution(options: AIRequestOptions): AsyncGenerator<string> {
    let { prompt, messages = [], model, apiKey, base64Image, maxTokens = 4096 } = options;

    // Clean model name
    model = model.trim().replace(/\s+/g, "");

    const call = async (forModel: string): Promise<string> => {
      let finalPrompt = prompt;
      if (base64Image) {
        finalPrompt = `[Note: User shared a screenshot but this model doesn't support images. Please ask them to describe what they see.]\n\n${prompt}`;
      }

      const body = {
        model: forModel,
        messages: [
          ...messages.map((m) => ({ role: m.role, content: m.content })),
          { role: "user", content: finalPrompt },
        ],
        temperature: 0.7,
        top_p: 0.9,
        max_tokens: maxTokens,
        stream: false,
      };

      console.log("[NVIDIA] Calling via Electron proxy");
      console.log("[NVIDIA] Model:", forModel);

      let result: Awaited<ReturnType<typeof window.cloakiq.nvidiaApiCall>>;
      try {
        result = await window.cloakiq.nvidiaApiCall(apiKey, body);
      } catch (err) {
        throw toTransportError(err, "NVIDIA");
      }

      console.log("[NVIDIA] Response status:", result.status);

      if (!result.ok) {
        console.error("[NVIDIA] API error:", result.data);
        throw new ApiError(
          extractApiErrorMessage(result.data, "NVIDIA", result.status),
          result.status,
          "nvidia",
        );
      }

      const response = JSON.parse(result.data);
      const content = response.choices?.[0]?.message?.content;
      const clean = content ? stripThink(typeof content === "string" ? content : String(content)) : "";
      if (clean) return clean;
      throw new Error("No content in NVIDIA response");
    };

    try {
      yield await call(model);
    } catch (error) {
      // A 404/410 says the model is not there (any more) on this account:
      // NVIDIA retires free-endpoint models without notice and the catalog
      // above is a snapshot that goes stale. Ask the account's own listing
      // for a stand-in and ask that instead; anything else (a bad key, a
      // quota) is the fallback chain's business, as before.
      const status = error instanceof ApiError ? error.status : undefined;
      const other =
        status === 404 || status === 410 ? await discoverNvidiaModel(apiKey, model) : undefined;
      if (!other) {
        console.error("[NVIDIA] Provider error:", error);
        throw error;
      }
      try {
        yield await call(other);
      } catch (retryError) {
        console.error("[NVIDIA] Provider error:", retryError);
        throw retryError;
      }
    }
  }

  listModels(): string[] {
    return NVIDIA_MODELS.map((m) => m.id);
  }
}
