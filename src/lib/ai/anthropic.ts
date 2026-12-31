import type { AIProvider, AIRequestOptions } from "./types";
import { ApiError, toTransportError, extractApiErrorMessage } from "./types";
import { stripThink } from "./thinkFilter";

export class AnthropicProvider implements AIProvider {
  name = "anthropic";

  listModels(): string[] {
    // claude-sonnet-4-5-20250929 is deprecated (as of 2026-09-30) and fully retires
    // 2026-11-30 (platform.claude.com/docs/en/about-claude/model-deprecations) — it
    // still works today but would silently stop in a few weeks, the same way NVIDIA's
    // models died with nobody noticing until users started filing tickets. Replaced
    // with claude-sonnet-5-5, Anthropic's own listed replacement for it and the
    // current flagship Sonnet. The other three below are all confirmed Active with no
    // retirement date set.
    return [
      "claude-sonnet-5",
      "claude-opus-5",
      "claude-haiku-4-5-20251001",
      "claude-sonnet-5-5",
    ];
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
    } = options;

    // CRITICAL FIX: Clean model name - remove all whitespace
    model = model.trim().replace(/\s+/g, "");

    try {
      const imageData = base64Image?.includes(",")
        ? base64Image.split(",")[1]
        : base64Image;

      const apiMessages = messages.map((m) => ({
        role: m.role,
        content: m.content,
      }));

      const currentContent: any[] = [];
      if (imageData) {
        currentContent.push({
          type: "image",
          source: {
            type: "base64",
            media_type: mimeType,
            data: imageData,
          },
        });
      }
      currentContent.push({ type: "text", text: prompt });

      apiMessages.push({
        role: "user",
        content: currentContent as any,
      });

      const body = {
        model,
        max_tokens: maxTokens,
        stream: false,
        messages: apiMessages,
        temperature: 0.7,
      };

      console.log("[Anthropic] Calling via Electron proxy");
      console.log("[Anthropic] Model:", model);

      let result: Awaited<ReturnType<typeof window.cloakiq.anthropicApiCall>>;
      try {
        result = await window.cloakiq.anthropicApiCall(apiKey, body);
      } catch (err) {
        throw toTransportError(err, "Anthropic");
      }

      console.log("[Anthropic] Response status:", result.status);

      if (!result.ok) {
        console.error("[Anthropic] API error:", result.data);
        throw new ApiError(
          extractApiErrorMessage(result.data, "Anthropic", result.status),
          result.status,
          "anthropic",
        );
      }

      const response = JSON.parse(result.data);
      // Every text block, in order: a thinking block may come first, and
      // reading only block [0] would take the model's working for the
      // reply (or nothing at all). Thinking blocks are skipped here.
      const blocks = Array.isArray(response.content) ? response.content : [];
      const joined = blocks
        .filter((b: any) => b?.type === "text" && typeof b.text === "string")
        .map((b: any) => b.text)
        .join("");
      const content = joined ? stripThink(joined) : "";
      
      if (content) {
        yield content;
      } else {
        throw new Error("No content in Anthropic response");
      }
    } catch (error) {
      console.error("[Anthropic] Provider error:", error);
      throw error;
    }
  }
}
