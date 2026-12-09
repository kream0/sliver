use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sliver_ui_dsl::frozen_system_prompt_prefix;
use std::sync::atomic::{AtomicU64, Ordering};

/// Telemetry tracking cloud prompt KV-cache reuse across streaming UI turns.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PromptCacheStats {
    pub prefix_sha256: String,
    pub prefix_bytes: usize,
    pub requests_prepared: u64,
    pub reported_cached_tokens: u64,
}

/// Manages the byte-for-byte immutable system prompt prefix so OpenAI, Anthropic, and Gemini
/// hit warm KV prefix caches (slashing TTFT by 50–80% and input token cost by up to 90%).
pub struct PromptCacheManager {
    frozen_prefix: String,
    prefix_sha256: String,
    cache_key: String,
    requests_prepared: AtomicU64,
    reported_cached_tokens: AtomicU64,
}

impl Default for PromptCacheManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptCacheManager {
    pub fn new() -> Self {
        let frozen_prefix = frozen_system_prompt_prefix();
        let mut hasher = Sha256::new();
        hasher.update(frozen_prefix.as_bytes());
        let prefix_sha256 = hex::encode(hasher.finalize());
        let cache_key = format!("sliver-openui-v1-{}", &prefix_sha256[..16]);

        Self {
            frozen_prefix,
            prefix_sha256,
            cache_key,
            requests_prepared: AtomicU64::new(0),
            reported_cached_tokens: AtomicU64::new(0),
        }
    }

    pub fn frozen_prefix(&self) -> &str {
        &self.frozen_prefix
    }

    pub fn prefix_sha256(&self) -> &str {
        &self.prefix_sha256
    }

    pub fn cache_key(&self) -> &str {
        &self.cache_key
    }

    pub fn record_request(&self) {
        self.requests_prepared.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_cached_tokens(&self, tokens: u64) {
        self.reported_cached_tokens
            .fetch_add(tokens, Ordering::Relaxed);
    }

    pub fn stats(&self) -> PromptCacheStats {
        PromptCacheStats {
            prefix_sha256: self.prefix_sha256.clone(),
            prefix_bytes: self.frozen_prefix.len(),
            requests_prepared: self.requests_prepared.load(Ordering::Relaxed),
            reported_cached_tokens: self.reported_cached_tokens.load(Ordering::Relaxed),
        }
    }

    /// Builds an Anthropic Messages API JSON payload with explicit `cache_control: {"type": "ephemeral"}`
    /// pinned to the end of the frozen 30-widget catalog prefix.
    pub fn build_anthropic_cached_payload(
        &self,
        model: &str,
        user_intent: &str,
        active_dsl_context: Option<&str>,
    ) -> Value {
        self.record_request();
        let user_content = match active_dsl_context {
            Some(ctx) if !ctx.trim().is_empty() => {
                format!("Current OpenUI Workspace:\n{ctx}\n\nEvolve Workspace: {user_intent}")
            }
            _ => format!("Synthesize OpenUI Workspace: {user_intent}"),
        };

        json!({
            "model": model,
            "max_tokens": 2048,
            "stream": true,
            "system": [
                {
                    "type": "text",
                    "text": self.frozen_prefix,
                    "cache_control": { "type": "ephemeral" }
                }
            ],
            "messages": [
                {
                    "role": "user",
                    "content": user_content
                }
            ]
        })
    }

    /// Builds an OpenAI Chat/Responses streaming payload with deterministic `prompt_cache_key`.
    pub fn build_openai_cached_payload(
        &self,
        model: &str,
        user_intent: &str,
        active_dsl_context: Option<&str>,
    ) -> Value {
        self.record_request();
        let user_content = match active_dsl_context {
            Some(ctx) if !ctx.trim().is_empty() => {
                format!("Current OpenUI Workspace:\n{ctx}\n\nEvolve Workspace: {user_intent}")
            }
            _ => format!("Synthesize OpenUI Workspace: {user_intent}"),
        };

        json!({
            "model": model,
            "stream": true,
            "prompt_cache_key": self.cache_key,
            "messages": [
                {
                    "role": "system",
                    "content": self.frozen_prefix
                },
                {
                    "role": "user",
                    "content": user_content
                }
            ]
        })
    }
}
