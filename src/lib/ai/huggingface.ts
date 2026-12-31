import type { AIProvider, AIRequestOptions } from "./types";
import { ApiError, toTransportError, extractApiErrorMessage } from "./types";
import { stripThink } from "./thinkFilter";

// Hugging Face's Inference Providers router is OpenAI-compatible: one
// token (Settings -> Access Tokens, with the "Make calls to Inference
// Providers" permission) reaches the hub's chat models through
// router.huggingface.co. The catch, checked December 2026: free accounts
// get NO inference credits, so routed calls answer 402 until credits are
// bought (or the account is PRO, which includes $2/month). The provider
// is still listed — a token carrying credits works with no other change —
// but out of the box it is a credits provider, not a free tier. Called
// through the Electron main-process proxy, like NVIDIA.
export const HUGGINGFACE_MODELS = [
  { id: "zai-org/GLM-5.3-Flash", name: "GLM 5.3 Flash" },
  { id: "deepseek-ai/DeepSeek-V4-Flash-0731", name: "DeepSeek V4 Flash" },
  { id: "Qwen/Qwen3.8-27B", name: "Qwen 3.8 27B" },
  { id: "openai/gpt-oss-120b", name: "GPT-OSS 120B" },
];

export class HuggingFaceProvider implements AIProvider {
  name = "Hugging Face";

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

      let result: Awaited<ReturnType<typeof window.cloakiq.huggingfaceApiCall>>;
      try {
        result = await window.cloakiq.huggingfaceApiCall(apiKey, body);
      } catch (err) {
        throw toTransportError(err, "Hugging Face");
      }

      if (!result.ok) {
        throw new ApiError(
          extractApiErrorMessage(result.data, "Hugging Face", result.status),
          result.status,
          "huggingface",
        );
      }

      const response = JSON.parse(result.data);
      const content = response.choices?.[0]?.message?.content;

      const clean = content ? stripThink(typeof content === "string" ? content : String(content)) : "";
      if (clean) {
        yield clean;
      } else {
        throw new Error("No content in Hugging Face response");
      }
    } catch (error) {
      throw error;
    }
  }

  listModels(): string[] {
    return HUGGINGFACE_MODELS.map((m) => m.id);
  }
}
