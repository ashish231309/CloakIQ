//! The AI providers the app knows and the models each one offers.
//!
//! Ported from `src/lib/ai/catalog.ts` and the `listModels` of every provider
//! in `src/lib/ai/`. The settings store uses it to make sure the saved
//! provider and model still exist; the AI layer uses it to choose a stand-in
//! model when an answer falls back to another provider.

/// One model a provider offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    pub id: &'static str,
    /// The name to show, when it differs from the id.
    pub name: &'static str,
    /// A line about the model, when there is one.
    pub description: &'static str,
    /// 1 is the fastest tier, 2 the standard one, 3 the most capable.
    pub quality: u8,
}

impl Model {
    const fn plain(id: &'static str, quality: u8) -> Model {
        Model {
            id,
            name: id,
            description: "",
            quality,
        }
    }

    const fn named(
        id: &'static str,
        name: &'static str,
        description: &'static str,
        quality: u8,
    ) -> Model {
        Model {
            id,
            name,
            description,
            quality,
        }
    }
}

const GROQ: &[Model] = &[
    Model::plain("openai/gpt-oss-120b", 2),
    Model::plain("openai/gpt-oss-20b", 2),
];

const GEMINI: &[Model] = &[
    Model::plain("gemini-3.6-flash", 2),
    Model::plain("gemini-3.8-flash", 2),
    Model::plain("gemini-3.1-flash-lite", 1),
];

const OPENROUTER: &[Model] = &[
    Model::named(
        "openrouter/auto",
        "Auto (Best Free)",
        "Automatically selects best free model",
        3,
    ),
    Model::named(
        "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
        "Nemotron 3 Nano Omni 30B",
        "Reasoning model by NVIDIA",
        1,
    ),
    Model::named(
        "nvidia/nemotron-3-super-120b-a12b:free",
        "Nemotron 3 Super 120B",
        "Large general model by NVIDIA",
        2,
    ),
    Model::named(
        "nvidia/nemotron-3-ultra-550b-a55b:free",
        "Nemotron 3 Ultra 550B",
        "NVIDIA's largest model, 1M context",
        2,
    ),
    Model::named(
        "nvidia/nemotron-3.5-lightning:free",
        "Nemotron 3.5 Lightning",
        "Fast general model by NVIDIA, 1M context",
        2,
    ),
    Model::named(
        "nvidia/nemotron-3.5-super-vl:free",
        "Nemotron 3.5 Super VL",
        "Vision-capable model by NVIDIA, 1M context",
        2,
    ),
    Model::named(
        "google/gemma-4-31b-it:free",
        "Gemma 4 31B IT",
        "Large instruction model by Google",
        2,
    ),
    Model::named(
        "google/gemma-4-26b-a4b-it:free",
        "Gemma 4 26B A4B IT",
        "Fast instruction model by Google",
        2,
    ),
    Model::named(
        "cohere/north-mini-code:free",
        "North Mini Code",
        "Code-focused model by Cohere",
        1,
    ),
    Model::named(
        "dots-studio/dots-3-note-preview:free",
        "Dots3 Note Preview",
        "512K context model by Dots Studio",
        2,
    ),
    Model::named(
        "liquid/lfm-2.5-2.6b:free",
        "LFM2.5 2.6B",
        "Compact fast model by Liquid AI",
        1,
    ),
    Model::named(
        "poolside/laguna-s-2.1:free",
        "Laguna S 2.1",
        "General model by Poolside",
        2,
    ),
    Model::named(
        "poolside/laguna-xs-2.1:free",
        "Laguna XS 2.1",
        "Compact fast model by Poolside",
        1,
    ),
    Model::named(
        "thinkingmachines/inkling:free",
        "Inkling",
        "General model by Thinking Machines, 1M context",
        2,
    ),
    Model::named(
        "thinkingmachines/inkling-small:free",
        "Inkling Small",
        "Compact model by Thinking Machines, 1M context",
        1,
    ),
    Model::named(
        "xingchen-agi/xing4.0-29b-a4b:free",
        "Xing4.0 29B A4B",
        "General model by XingChen AGI",
        2,
    ),
];

const NVIDIA: &[Model] = &[
    // Every ID from the previous list failed at chat time while passing the
    // key test: /v1/models lists models that then refuse chat completions
    // ("Function not found for account", checked live 2026-10-24), so a
    // green key test says nothing about any model answering.
    // nvidia/llama-3.1-nemotron-70b-instruct (was the default): listed, chat
    // 404. mistralai/mixtral-8x22b-v0.1: listed, never confirmed callable
    // (its -instruct- sibling answers 410 end-of-life). deepseek-ai/
    // deepseek-v4.1-flash: listed, no answer within 150 s in the same probe.
    // Before those, three more IDs had EOL'd outright (410):
    // nemotron-super-49b-v1.5 and llama-3.3-70b-instruct on 2026-08-26,
    // mixtral-8x7b-instruct-v0.1 on 2026-07-27. openai/gpt-oss-20b answered
    // in that probe but its free endpoint was retired on 2026-11-18, so it
    // answers 410 end-of-life now.
    // glm-5.3-flash and nemotron-3.5-lightning each answered a live chat
    // request (HTTP 200) in that probe; gemma-4-31b-it is on the December
    // 2026 Free Endpoint catalog. NIM still stalls intermittently on free
    // keys; the request timeout plus provider fallback cover a stall.
    // Mirrors NVIDIA_MODELS in src/lib/ai/nvidia.ts.
    Model::named("google/gemma-4-31b-it", "Gemma 4 31B", "", 2),
    Model::named("z-ai/glm-5.3-flash", "GLM 5.3 Flash", "", 2),
    Model::named(
        "nvidia/nemotron-3.5-lightning-30b-a3b",
        "Nemotron 3.5 Lightning 30B",
        "",
        2,
    ),
];

const REQUESTY: &[Model] = &[
    // The $0 models on Requesty's gateway: 200 requests a day shared
    // across them, no card (checked December 2026). Only the $0 ids are
    // free; the rest of the catalogue is pay-as-you-go.
    // Mirrors REQUESTY_MODELS in src/lib/ai/requesty.ts.
    Model::named(
        "nvidia/nemotron-3-ultra-550b-a55b",
        "Nemotron 3 Ultra 550B",
        "",
        2,
    ),
    Model::named(
        "nvidia/nemotron-3-super-120b-a12b",
        "Nemotron 3 Super 120B",
        "",
        2,
    ),
    Model::named(
        "nvidia/nemotron-3.5-lightning-30b-a3b",
        "Nemotron 3.5 Lightning 30B",
        "",
        2,
    ),
    Model::named("google/gemma-4-31b-it", "Gemma 4 31B", "", 2),
];

const COHERE: &[Model] = &[
    // Trial keys are free with no card: 1,000 calls a month (checked
    // December 2026). Mirrors COHERE_MODELS in src/lib/ai/cohere.ts.
    Model::named("command-a-plus-05-2026", "Command A+", "", 2),
    Model::named("command-a-03-2025", "Command A", "", 2),
    Model::named("north-mini-code-1-0", "North Mini Code", "", 1),
];

const HUGGINGFACE: &[Model] = &[
    // One token reaches the whole Inference Providers router, but free
    // accounts get no inference credits (checked December 2026): calls
    // answer 402 until credits are bought or the account is PRO.
    // Mirrors HUGGINGFACE_MODELS in src/lib/ai/huggingface.ts.
    Model::named("zai-org/GLM-5.3-Flash", "GLM 5.3 Flash", "", 2),
    Model::named(
        "deepseek-ai/DeepSeek-V4-Flash-0731",
        "DeepSeek V4 Flash",
        "",
        2,
    ),
    Model::named("Qwen/Qwen3.8-27B", "Qwen 3.8 27B", "", 2),
    Model::named("openai/gpt-oss-120b", "GPT-OSS 120B", "", 2),
];

const OPENAI: &[Model] = &[
    Model::plain("gpt-5.6-sol", 3),
    Model::plain("gpt-5.6-terra", 2),
    Model::plain("gpt-5.6-luna", 2),
    Model::plain("gpt-4o", 1),
];

const ANTHROPIC: &[Model] = &[
    Model::plain("claude-sonnet-5", 2),
    Model::plain("claude-opus-5", 3),
    Model::plain("claude-haiku-4-5-20251001", 2),
    Model::plain("claude-sonnet-5-5", 2),
];

const GROK: &[Model] = &[
    Model::plain("grok-4.6", 3),
    Model::plain("grok-4.5", 2),
    Model::plain("grok-4.3", 2),
];

/// A provider of AI answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Provider {
    Groq,
    Gemini,
    OpenRouter,
    Nvidia,
    Requesty,
    Cohere,
    HuggingFace,
    OpenAi,
    Anthropic,
    Grok,
}

/// The order fallback candidates are considered in before any speed
/// measurement is taken into account.
pub const FALLBACK_ORDER: [Provider; 10] = [
    Provider::Gemini,
    Provider::Groq,
    Provider::OpenRouter,
    Provider::Nvidia,
    Provider::Requesty,
    Provider::Cohere,
    Provider::HuggingFace,
    Provider::OpenAi,
    Provider::Anthropic,
    Provider::Grok,
];

impl Provider {
    /// Every provider, in the order the settings screen lists them.
    pub const ALL: [Provider; 10] = [
        Provider::Groq,
        Provider::Gemini,
        Provider::OpenRouter,
        Provider::Nvidia,
        Provider::Requesty,
        Provider::Cohere,
        Provider::HuggingFace,
        Provider::OpenAi,
        Provider::Anthropic,
        Provider::Grok,
    ];

    /// The name the provider is stored under.
    pub fn name(self) -> &'static str {
        match self {
            Provider::Groq => "groq",
            Provider::Gemini => "gemini",
            Provider::OpenRouter => "openrouter",
            Provider::Nvidia => "nvidia",
            Provider::Requesty => "requesty",
            Provider::Cohere => "cohere",
            Provider::HuggingFace => "huggingface",
            Provider::OpenAi => "openai",
            Provider::Anthropic => "anthropic",
            Provider::Grok => "grok",
        }
    }

    /// The provider with this stored name, if there is one.
    pub fn from_name(name: &str) -> Option<Provider> {
        Provider::ALL
            .into_iter()
            .find(|provider| provider.name() == name)
    }

    /// The name to show to the user.
    pub fn label(self) -> &'static str {
        match self {
            Provider::Groq => "Groq",
            Provider::Gemini => "Gemini",
            Provider::OpenRouter => "OpenRouter",
            Provider::Nvidia => "NVIDIA",
            Provider::Requesty => "Requesty",
            Provider::Cohere => "Cohere",
            Provider::HuggingFace => "Hugging Face",
            Provider::OpenAi => "OpenAI",
            Provider::Anthropic => "Anthropic",
            Provider::Grok => "Grok",
        }
    }

    /// The models the provider offers, best default first.
    pub fn models(self) -> &'static [Model] {
        match self {
            Provider::Groq => GROQ,
            Provider::Gemini => GEMINI,
            Provider::OpenRouter => OPENROUTER,
            Provider::Nvidia => NVIDIA,
            Provider::Requesty => REQUESTY,
            Provider::Cohere => COHERE,
            Provider::HuggingFace => HUGGINGFACE,
            Provider::OpenAi => OPENAI,
            Provider::Anthropic => ANTHROPIC,
            Provider::Grok => GROK,
        }
    }

    /// The model to use when the user has not chosen one.
    pub fn default_model(self) -> &'static str {
        self.models().first().map_or("", |model| model.id)
    }

    pub fn has_model(self, model: &str) -> bool {
        self.models().iter().any(|candidate| candidate.id == model)
    }

    /// The quality tier of a model; a model that is not listed is standard.
    pub fn quality(self, model: &str) -> u8 {
        self.models()
            .iter()
            .find(|candidate| candidate.id == model)
            .map_or(2, |candidate| candidate.quality)
    }

    /// Whether the provider's models can look at a screenshot.
    pub fn sees_images(self) -> bool {
        !matches!(
            self,
            Provider::Groq
                | Provider::Nvidia
                | Provider::Requesty
                | Provider::Cohere
                | Provider::HuggingFace
        )
    }

    /// The address a connection is opened to before timing a model.
    pub fn warm_host(self) -> &'static str {
        match self {
            Provider::Gemini => "https://generativelanguage.googleapis.com/",
            Provider::Groq => "https://api.groq.com/",
            Provider::OpenAi => "https://api.openai.com/",
            Provider::Anthropic => "https://api.anthropic.com/",
            Provider::OpenRouter => "https://openrouter.ai/",
            Provider::Nvidia => "https://integrate.api.nvidia.com/",
            Provider::Requesty => "https://router.requesty.ai/",
            Provider::Cohere => "https://api.cohere.ai/",
            Provider::HuggingFace => "https://router.huggingface.co/",
            Provider::Grok => "https://api.x.ai/",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_has_models_and_a_distinct_name() {
        for provider in Provider::ALL {
            assert!(!provider.models().is_empty(), "{provider:?}");
            assert!(!provider.default_model().is_empty());
            assert_eq!(Provider::from_name(provider.name()), Some(provider));
            for model in provider.models() {
                assert!((1..=3).contains(&model.quality), "{model:?}");
            }
        }
        assert_eq!(Provider::from_name("mistral"), None);
        assert_eq!(Provider::from_name(""), None);
    }

    #[test]
    fn the_fallback_order_is_every_provider_once_each() {
        let mut seen = Provider::ALL.to_vec();
        for provider in FALLBACK_ORDER {
            let at = seen
                .iter()
                .position(|candidate| *candidate == provider)
                .unwrap_or_else(|| panic!("{provider:?} is not a provider"));
            seen.remove(at);
        }
        assert!(seen.is_empty());
    }

    #[test]
    fn openrouter_falls_back_to_its_router() {
        assert_eq!(Provider::OpenRouter.default_model(), "openrouter/auto");
        assert_eq!(Provider::OpenRouter.quality("openrouter/auto"), 3);
        assert_eq!(
            Provider::OpenRouter.quality("cohere/north-mini-code:free"),
            1
        );
        assert_eq!(
            Provider::OpenRouter.quality("google/gemma-4-31b-it:free"),
            2
        );
        assert_eq!(Provider::OpenRouter.quality("something/else"), 2);
    }

    #[test]
    fn only_the_text_only_providers_cannot_see_images() {
        let blind: Vec<Provider> = Provider::ALL
            .into_iter()
            .filter(|provider| !provider.sees_images())
            .collect();
        assert_eq!(
            blind,
            [
                Provider::Groq,
                Provider::Nvidia,
                Provider::Requesty,
                Provider::Cohere,
                Provider::HuggingFace,
            ]
        );
    }
}
