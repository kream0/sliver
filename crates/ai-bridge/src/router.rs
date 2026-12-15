use serde::{Deserialize, Serialize};
use sliver_host_core::HostSecretVault;

/// Two-Tier Model Routing Target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelTier {
    /// < 300 ms TTFT, > 150 tok/s: Layout tweaks, filter mutations, tool bindings, simple views.
    Fast,
    /// Frontier Reasoning: Multi-panel workspaces, complex `@compute` analytics, deep architecture.
    Deep,
}

impl ModelTier {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fast => "Fast Tier (<300ms TTFT)",
            Self::Deep => "Deep Frontier Tier",
        }
    }
}

/// Supported Multi-Provider Native AI Backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AiProvider {
    Gemini,
    Anthropic,
    OpenAi,
    Groq,
    DeepSeek,
    Xai,
    OpenRouter,
    Ollama,
    LocalSynthetic,
}

impl AiProvider {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Gemini => "Google Gemini",
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::Groq => "Groq LPU",
            Self::DeepSeek => "DeepSeek",
            Self::Xai => "xAI",
            Self::OpenRouter => "OpenRouter",
            Self::Ollama => "Ollama Local",
            Self::LocalSynthetic => "SLIVER Local Stream Engine",
        }
    }

    pub const fn secret_key_name(self) -> Option<&'static str> {
        match self {
            Self::Gemini => Some("GEMINI_API_KEY"),
            Self::Anthropic => Some("ANTHROPIC_API_KEY"),
            Self::OpenAi => Some("OPENAI_API_KEY"),
            Self::Groq => Some("GROQ_API_KEY"),
            Self::DeepSeek => Some("DEEPSEEK_API_KEY"),
            Self::Xai => Some("XAI_API_KEY"),
            Self::OpenRouter => Some("OPENROUTER_API_KEY"),
            Self::Ollama | Self::LocalSynthetic => None,
        }
    }
}

/// Selected provider, model identifier, and routing rationale produced in <20µs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteSelection {
    pub provider: AiProvider,
    pub model_id: String,
    pub tier: ModelTier,
    pub complexity_score: u32,
    pub rationale: String,
}

/// Sub-20µs deterministic two-tier model router with automatic credential-aware fallback.
#[derive(Debug, Default, Clone)]
pub struct TwoTierModelRouter {
    preferred_provider: Option<AiProvider>,
}

/// The tier a stream asks for: the router's choice from the prompt, or a forced one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TierChoice {
    #[default]
    Auto,
    Fast,
    Deep,
}

impl TwoTierModelRouter {
    pub fn new(preferred_provider: Option<AiProvider>) -> Self {
        Self { preferred_provider }
    }

    /// Classifies user intent into Fast vs Deep tier and selects the optimal warm provider.
    pub fn route(
        &self,
        prompt: &str,
        has_existing_workspace: bool,
        choice: TierChoice,
        vault: &HostSecretVault,
    ) -> RouteSelection {
        let lower = prompt.to_ascii_lowercase();
        let mut score: u32 = 0;

        const DEEP_SIGNALS: &[&str] = &[
            "multi-panel",
            "workspace",
            "architect",
            "analytics",
            "orderbook",
            "quant",
            "triage",
            "incident",
            "pipeline",
            "synthesize",
            "dashboard",
            "research",
            "sql",
            "correlate",
            "security",
            "game",
            "jeu ",
            "jeux",
            "simulat",
            "physics",
            "playable",
            "editor",
        ];
        const FAST_SIGNALS: &[&str] = &[
            "filter", "sort", "color", "rename", "slider", "toggle", "hide", "show", "tweak",
            "button", "tab", "compact",
        ];

        for kw in DEEP_SIGNALS {
            if lower.contains(kw) {
                score += 25;
            }
        }
        if prompt.len() > 140 {
            score += 20;
        }
        if !has_existing_workspace {
            score += 15;
        }
        for kw in FAST_SIGNALS {
            if lower.contains(kw) {
                score = score.saturating_sub(20);
            }
        }

        let tier = match choice {
            TierChoice::Deep => ModelTier::Deep,
            TierChoice::Fast => ModelTier::Fast,
            TierChoice::Auto if score >= 40 => ModelTier::Deep,
            TierChoice::Auto => ModelTier::Fast,
        };

        let provider = self.select_available_provider(vault);
        self.selection(provider, tier, score)
    }

    /// The configured providers in the order to try them, the first one being `route`'s choice.
    /// The window falls back to the next one when a provider fails before its first line.
    pub fn route_chain(
        &self,
        prompt: &str,
        has_existing_workspace: bool,
        choice: TierChoice,
        vault: &HostSecretVault,
    ) -> Vec<RouteSelection> {
        let first = self.route(prompt, has_existing_workspace, choice, vault);
        let (tier, score) = (first.tier, first.complexity_score);
        let mut chain = vec![first];
        for candidate in self.cloud_order() {
            if chain.iter().all(|r| r.provider != candidate) && provider_is_configured(candidate, vault) {
                chain.push(self.selection(candidate, tier, score));
            }
        }
        chain
    }

    fn selection(&self, provider: AiProvider, tier: ModelTier, score: u32) -> RouteSelection {
        let model_id = model_override(provider, tier)
            .unwrap_or_else(|| model_for_provider_and_tier(provider, tier).to_string());
        let rationale = match tier {
            ModelTier::Fast => format!(
                "Complexity score {score} (<40): routed to {} Fast Tier for <300ms TTFT",
                provider.name()
            ),
            ModelTier::Deep => format!(
                "Complexity score {score} (>=40): escalated to {} Deep Tier for multi-panel synthesis",
                provider.name()
            ),
        };

        RouteSelection {
            provider,
            model_id,
            tier,
            complexity_score: score,
            rationale,
        }
    }

    fn select_available_provider(&self, vault: &HostSecretVault) -> AiProvider {
        if let Some(pref) = self.preferred_provider {
            if provider_is_configured(pref, vault) {
                return pref;
            }
        }
        for candidate in self.cloud_order() {
            if provider_is_configured(candidate, vault) {
                return candidate;
            }
        }
        if vault.get_for_host_transport("OLLAMA_HOST").is_some() {
            return AiProvider::Ollama;
        }
        AiProvider::LocalSynthetic
    }
}

impl TwoTierModelRouter {
    /// OpenRouter first (a free model), then DeepSeek, then the other cloud providers.
    fn cloud_order(&self) -> [AiProvider; 7] {
        [
            AiProvider::OpenRouter,
            AiProvider::DeepSeek,
            AiProvider::Gemini,
            AiProvider::Anthropic,
            AiProvider::OpenAi,
            AiProvider::Groq,
            AiProvider::Xai,
        ]
    }
}

fn provider_is_configured(provider: AiProvider, vault: &HostSecretVault) -> bool {
    match provider.secret_key_name() {
        Some(key) => vault
            .get_for_host_transport(key)
            .is_some_and(|v| !v.trim().is_empty()),
        None => true,
    }
}

/// `SLIVER_DEEPSEEK_FAST_MODEL` / `SLIVER_DEEPSEEK_DEEP_MODEL` (and the same for each
/// provider) replace the built-in model names, e.g. `deepseek-v4-pro` for the deep tier.
fn model_override(provider: AiProvider, tier: ModelTier) -> Option<String> {
    let provider = format!("{provider:?}").to_uppercase();
    let tier = match tier {
        ModelTier::Fast => "FAST",
        ModelTier::Deep => "DEEP",
    };
    std::env::var(format!("SLIVER_{provider}_{tier}_MODEL"))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn model_for_provider_and_tier(provider: AiProvider, tier: ModelTier) -> &'static str {
    match (provider, tier) {
        (AiProvider::Gemini, ModelTier::Fast) => "gemini-2.5-flash",
        (AiProvider::Gemini, ModelTier::Deep) => "gemini-2.5-pro",
        (AiProvider::Anthropic, ModelTier::Fast) => "claude-haiku-4-5",
        (AiProvider::Anthropic, ModelTier::Deep) => "claude-sonnet-4-5",
        (AiProvider::OpenAi, ModelTier::Fast) => "gpt-4.1-mini",
        (AiProvider::OpenAi, ModelTier::Deep) => "gpt-4.1",
        (AiProvider::Groq, ModelTier::Fast) => "llama-3.3-70b-versatile",
        (AiProvider::Groq, ModelTier::Deep) => "llama-3.3-70b-versatile",
        // `deepseek-chat` and `deepseek-reasoner` were retired on 2026-07-24 and now answer as
        // `deepseek-flash`. The fast tier turns thinking off (see `AiTransport`), the deep tier
        // keeps it on.
        (AiProvider::DeepSeek, ModelTier::Fast) => "deepseek-flash",
        (AiProvider::DeepSeek, ModelTier::Deep) => "deepseek-flash",
        (AiProvider::OpenRouter, _) => "meta/muse-ember-1.1:free",
        (AiProvider::Xai, ModelTier::Fast) => "grok-3-mini",
        (AiProvider::Xai, ModelTier::Deep) => "grok-3",
        (AiProvider::Ollama, ModelTier::Fast) => "qwen2.5-coder:7b",
        (AiProvider::Ollama, ModelTier::Deep) => "qwen2.5-coder:32b",
        (AiProvider::LocalSynthetic, ModelTier::Fast) => "sliver-fast-stream-v1",
        (AiProvider::LocalSynthetic, ModelTier::Deep) => "sliver-deep-architect-v1",
    }
}
