import type { AIProvider, AIRequestOptions } from "./types";
import { ApiError, toTransportError, extractApiErrorMessage } from "./types";
import { stripThink } from "./thinkFilter";

// Cohere's trial key is free and needs no card: 1,000 API calls a month
// per account and 20 chat requests a minute per model (checked December
// 2026; trial keys are for evaluation, not production). The models below
// answered live chat requests on trial keys in October 2026 probes.
// north-mini-code-1-0 is free on every key type. The OpenAI-shaped
// compatibility endpoint is called through the Electron main-process
// proxy (no CORS from a browser), like NVIDIA's.
export const COHERE_MODELS = [
  { id: "command-a-plus-05-2026", name: "Command A+" },
  { id: "command-a-03-2025", name: "Command A" },
  { id: "north-mini-code-1-0", name: "North Mini Code" },
];

export class CohereProvider implements AIProvider {
  name = "Cohere";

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

      let result: Awaited<ReturnType<typeof window.cloakiq.cohereApiCall>>;
      try {
        result = await window.cloakiq.cohereApiCall(apiKey, body);
      } catch (err) {
        throw toTransportError(err, "Cohere");
      }

      if (!result.ok) {
        throw new ApiError(
          extractApiErrorMessage(result.data, "Cohere", result.status),
          result.status,
          "cohere",
        );
      }

      const response = JSON.parse(result.data);
      const content = response.choices?.[0]?.message?.content;

      const clean = content ? stripThink(typeof content === "string" ? content : String(content)) : "";
      if (clean) {
        yield clean;
      } else {
        throw new Error("No content in Cohere response");
      }
    } catch (error) {
      throw error;
    }
  }

  listModels(): string[] {
    return COHERE_MODELS.map((m) => m.id);
  }
}
