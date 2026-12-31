import type { AIProvider, AIRequestOptions } from "./types";
import { ApiError, toTransportError, extractApiErrorMessage } from "./types";
import { stripThink } from "./thinkFilter";

// Requesty is an OpenAI-compatible gateway whose $0 models are free with
// no card: new organisations get 200 requests a day and 20 a minute,
// shared across every free model, resetting daily (checked December
// 2026). Only the ids below are free; the rest of the catalogue is
// pay-as-you-go, so the list stops at the $0 slice. Called through the
// Electron main-process proxy (no CORS from a browser), like NVIDIA.
export const REQUESTY_MODELS = [
  { id: "nvidia/nemotron-3-ultra-550b-a55b", name: "Nemotron 3 Ultra 550B" },
  { id: "nvidia/nemotron-3-super-120b-a12b", name: "Nemotron 3 Super 120B" },
  { id: "nvidia/nemotron-3.5-lightning-30b-a3b", name: "Nemotron 3.5 Lightning 30B" },
  { id: "google/gemma-4-31b-it", name: "Gemma 4 31B" },
];

export class RequestyProvider implements AIProvider {
  name = "Requesty";

  async *streamSolution(options: AIRequestOptions): AsyncGenerator<string> {
    let { prompt, messages = [], model, apiKey, base64Image, maxTokens = 4096 } = options;

    // Clean model name
    model = model.trim().replace(/\s+/g, "");

    try {
      let finalPrompt = prompt;
      if (base64Image) {
        finalPrompt = `[Note: User shared a screenshot but this model doesn't support images. Please ask them to describe what they see.]\n\n${prompt}`;
      }

      const body = {
        model,
        messages: [
          ...messages.map((m) => ({ role: m.role, content: m.content })),
          { role: "user", content: finalPrompt },
        ],
        temperature: 0.7,
        top_p: 0.9,
        max_tokens: maxTokens,
        stream: false,
      };

      let result: Awaited<ReturnType<typeof window.cloakiq.requestyApiCall>>;
      try {
        result = await window.cloakiq.requestyApiCall(apiKey, body);
      } catch (err) {
        throw toTransportError(err, "Requesty");
      }

      if (!result.ok) {
        throw new ApiError(
          extractApiErrorMessage(result.data, "Requesty", result.status),
          result.status,
          "requesty",
        );
      }

      const response = JSON.parse(result.data);
      const content = response.choices?.[0]?.message?.content;

      const clean = content ? stripThink(typeof content === "string" ? content : String(content)) : "";
      if (clean) {
        yield clean;
      } else {
        throw new Error("No content in Requesty response");
      }
    } catch (error) {
      throw error;
    }
  }

  listModels(): string[] {
    return REQUESTY_MODELS.map((m) => m.id);
  }
}
