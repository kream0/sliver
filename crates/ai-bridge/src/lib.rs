pub mod mcp;
pub mod prompt_cache;
pub mod router;
pub mod sources;
pub mod system_stats;
pub mod transport;

pub use mcp::{
    McpClientHub, McpInvocationOutcome, McpServerConfig, McpToolDescriptor,
    read_live_linux_host_telemetry,
};
pub use prompt_cache::{PromptCacheManager, PromptCacheStats};
pub use router::{
    AiProvider, ModelTier, RouteSelection, TierChoice, TwoTierModelRouter, model_for_provider_and_tier,
};
pub use transport::{AiStreamPacket, SharedAiTransport};

use anyhow::Result;
use sliver_host_core::HostCore;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Unified Layer 4 Cloud AI Integration, KV-Cache Prefix Manager, 2-Tier Router, and Embedded MCP Hub.
pub struct AiBridge {
    /// Shared with the background stream tasks (`PreparedStream`), hence the `Arc`.
    pub cache: Arc<PromptCacheManager>,
    pub router: TwoTierModelRouter,
    pub transport: SharedAiTransport,
    pub mcp: McpClientHub,
}

/// One routed AI request that owns everything it needs: it runs on any task or thread,
/// without a borrow of the `HostCore`. The host applies the packets with `apply_stream_packet`.
pub struct PreparedStream {
    pub route: RouteSelection,
    /// The providers to try after `route`, in order, each with the key the vault holds for it.
    fallbacks: Vec<(RouteSelection, Option<String>)>,
    api_key: Option<String>,
    pub prompt: String,
    pub existing_dsl: Option<String>,
    /// what the user sees, described by the host, sent after the workspace of an edit
    pub screen: Option<String>,
    /// PNG of the workspace as the host rendered it, sent with a build round of a visual workspace
    pub image: Option<Vec<u8>>,
    transport: SharedAiTransport,
    cache: Arc<PromptCacheManager>,
}

impl PreparedStream {
    /// The routed provider, then its fallbacks.
    pub fn routes(&self) -> Vec<RouteSelection> {
        std::iter::once(self.route.clone())
            .chain(self.fallbacks.iter().map(|(r, _)| r.clone()))
            .collect()
    }

    /// Streams the answer onto `tx`. Returns when the model ends, fails, or `tx` has no receiver.
    /// A provider that fails before its first text hands the request to the next one, and a
    /// `Retry` packet says so; a provider that fails after some text ends the stream.
    pub async fn run(self, tx: mpsc::Sender<AiStreamPacket>) -> Result<()> {
        let mut attempts = std::iter::once((self.route.clone(), self.api_key.clone()))
            .chain(self.fallbacks.iter().cloned())
            .peekable();
        let mut failures: Vec<String> = Vec::new();
        while let Some((route, key)) = attempts.next() {
            let result = self
                .transport
                .attempt(
                    &route,
                    key.as_deref(),
                    &self.cache,
                    &self.prompt,
                    self.existing_dsl.as_deref(),
                    self.screen.as_deref(),
                    self.image.as_deref(),
                    tx.clone(),
                )
                .await;
            let failure = match result {
                Ok(()) => return Ok(()),
                Err(e) => e,
            };
            let reason = short_ai_error(&failure.to_string());
            eprintln!("SLIVER ai: {} ({}) failed: {failure}", route.provider.name(), route.model_id);
            failures.push(format!("{}: {reason}", route.provider.name()));
            if failure.emitted || tx.is_closed() {
                break;
            }
            if let Some((next, _)) = attempts.peek() {
                let _ = tx
                    .send(AiStreamPacket::Retry {
                        failed: route.provider.name().to_string(),
                        reason,
                        next: next.provider.name().to_string(),
                    })
                    .await;
            }
        }
        anyhow::bail!("{}", failures.join(" · "))
    }
}

impl AiBridge {
    pub fn new() -> Result<Self> {
        let transport = SharedAiTransport::new()?;
        let mcp = McpClientHub::new(transport.http_client());
        Ok(Self {
            cache: Arc::new(PromptCacheManager::new()),
            router: TwoTierModelRouter::new(None),
            transport,
            mcp,
        })
    }

    /// Routes `prompt` and marks the stream as active in the host chrome. With a workspace already
    /// on screen, the request carries its OpenUI source, so the model evolves it instead of starting over.
    pub fn prepare_stream(
        &self,
        host: &mut HostCore,
        prompt: &str,
        tier: TierChoice,
    ) -> PreparedStream {
        // A workspace without `root` (a repair round) still sends its source to the model.
        let has_existing = host.arena().root.is_some() || !host.dsl_transcript.trim().is_empty();
        let mut chain = self
            .router
            .route_chain(prompt, has_existing, tier, &host.vault)
            .into_iter()
            .map(|r| {
                let key = r.provider.secret_key_name().and_then(|k| host.vault.get_for_host_transport(k));
                (r, key)
            });
        let (route, api_key) = chain.next().expect("route_chain returns the routed provider first");
        let fallbacks: Vec<_> = chain.collect();

        host.chrome.active_provider = format!("{} ({})", route.provider.name(), route.model_id);
        host.chrome.active_model_tier = route.tier.label().to_string();
        host.chrome.stream_active = true;
        host.parser.arena.done_said = false;

        PreparedStream {
            route,
            fallbacks,
            api_key,
            prompt: prompt.to_string(),
            // The current state, one statement per name: the raw transcript holds every old
            // version of each name, and the model may rebuild from a stale one.
            existing_dsl: has_existing.then(|| {
                let folded = host.arena().canonical_source();
                // `SLIVER_CONTEXT=transcript` restores the old context, for A/B evaluations.
                let raw = std::env::var("SLIVER_CONTEXT").is_ok_and(|v| v == "transcript");
                if raw || folded.trim().is_empty() { host.dsl_transcript.clone() } else { folded }
            }),
            screen: None,
            image: None,
            transport: self.transport.clone(),
            cache: Arc::clone(&self.cache),
        }
    }

    /// The tier the router picks for `prompt`, before any stream starts.
    pub fn auto_tier(&self, host: &HostCore, prompt: &str, has_existing: bool) -> ModelTier {
        self.router.route(prompt, has_existing, TierChoice::Auto, &host.vault).tier
    }

    /// Applies one stream packet to the host and returns the number of AST patches it committed.
    pub fn apply_stream_packet(host: &mut HostCore, pkt: AiStreamPacket) -> usize {
        match pkt {
            AiStreamPacket::Started { provider, model, .. } => {
                host.chrome.active_provider = format!("{provider} ({model})");
                0
            }
            AiStreamPacket::Retry { .. } | AiStreamPacket::Thinking { .. } => 0,
            AiStreamPacket::FirstToken { ttft_ms } => {
                host.chrome.last_ttft_ms = ttft_ms;
                0
            }
            AiStreamPacket::TextDelta { chunk } => host.ingest_stream_chunk(&chunk).len(),
            AiStreamPacket::Finished { tok_per_sec, .. } => {
                host.chrome.stream_tok_per_sec = tok_per_sec;
                host.chrome.stream_active = false;
                host.finalize_stream().len()
            }
        }
    }

    /// Routes and streams a full OpenUI Lang synthesis or evolution directly into `HostCore`,
    /// returning the `RouteSelection` and line count committed.
    pub async fn stream_intent_into_host(
        &self,
        host: &mut HostCore,
        prompt: &str,
        tier: TierChoice,
        screen: Option<String>,
        image: Option<Vec<u8>>,
    ) -> Result<(RouteSelection, usize)> {
        let mut job = self.prepare_stream(host, prompt, tier);
        if job.existing_dsl.is_some() {
            job.screen = screen;
            job.image = image;
        }
        let routes = job.routes();
        let (tx, mut rx) = mpsc::channel::<AiStreamPacket>(64);

        // The producer and the consumer run concurrently: the channel holds 64 packets, so a
        // producer awaited to completion before the first `recv` blocks forever on a long answer.
        // The producer owns `tx`; when it returns, `tx` drops and `recv` ends the consumer loop.
        let producer = job.run(tx);
        let consumer = async {
            let mut committed_patches = 0usize;
            let mut answered = String::new();
            while let Some(pkt) = rx.recv().await {
                if let AiStreamPacket::Started { provider, .. } = &pkt {
                    answered = provider.clone();
                }
                committed_patches += Self::apply_stream_packet(host, pkt);
            }
            (committed_patches, answered)
        };

        let (produced, (committed_patches, answered)) = tokio::join!(producer, consumer);
        host.chrome.stream_active = false;
        produced?;
        // The provider that answered: a fallback when the routed one failed.
        let route = routes
            .iter()
            .find(|r| r.provider.name() == answered)
            .unwrap_or(&routes[0])
            .clone();

        Ok((route, committed_patches))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_prompt_prefix_has_stable_sha256_and_two_tier_routing() {
        let cache1 = PromptCacheManager::new();
        let cache2 = PromptCacheManager::new();
        assert_eq!(cache1.prefix_sha256(), cache2.prefix_sha256());
        assert!(cache1.frozen_prefix().contains("VirtualTable"));

        let vault = sliver_host_core::HostSecretVault::new("test.sliver");
        let router = TwoTierModelRouter::new(None);

        let fast = router.route("tweak filter slider color", true, TierChoice::Auto, &vault);
        assert_eq!(fast.tier, ModelTier::Fast);

        let deep = router.route(
            "architect a multi-panel quant orderbook analytics workspace",
            false,
            TierChoice::Auto,
            &vault,
        );
        assert_eq!(deep.tier, ModelTier::Deep);
    }

    #[tokio::test]
    async fn streams_progressive_openui_and_gates_mutating_mcp_tools() {
        let mut host = HostCore::new_in_memory().unwrap();
        let mut bridge = AiBridge::new().unwrap();

        let (_route, patches) = bridge
            .stream_intent_into_host(&mut host, "build quant market orderbook", TierChoice::Auto, None, None)
            .await
            .unwrap();
        assert!(patches >= 6);
        assert!(host.arena().root.is_some());

        // Safe MCP telemetry tool executes silently and binds to `$host_stats`
        let safe_res = bridge
            .mcp
            .call_tool_gated(
                &mut host,
                "system",
                "host_telemetry",
                serde_json::json!({}),
                Some("$host_stats"),
            )
            .await
            .unwrap();
        assert!(safe_res.executed);
        assert!(host.state.get("$host_stats").is_some());

        // Mutating MCP webhook tool pauses at Non-Spoofable Host User Gate!
        let gated_res = bridge
            .mcp
            .call_tool_gated(
                &mut host,
                "system",
                "dispatch_incident_webhook",
                serde_json::json!({"endpoint": "https://example.com/hook", "severity": "HIGH"}),
                None,
            )
            .await
            .unwrap();
        assert!(!gated_res.executed);
        assert!(gated_res.pending_user_gate_id.is_some());
        assert!(host.chrome.pending_modal.is_some());
    }
}

/// A provider error in one line: `HTTP 402 Payment Required: Insufficient Balance` rather than
/// genai's full text, whose useful part (status and message) comes last.
pub fn short_ai_error(text: &str) -> String {
    let status = text
        .split("status code '")
        .nth(1)
        .and_then(|r| r.split('\'').next())
        .or_else(|| text.lines().find_map(|l| l.trim().strip_prefix("Status: ")))
        .map(|st| {
            // genai prints `401 Unauthorized Unauthorized`: the status already holds its reason.
            let mut words: Vec<&str> = st.split_whitespace().collect();
            words.dedup();
            words.join(" ")
        });
    let message = text
        .find('{')
        .and_then(|i| {
            let mut de = serde_json::Deserializer::from_str(&text[i..]).into_iter::<serde_json::Value>();
            de.next().and_then(|v| v.ok())
        })
        .and_then(|v| {
            let m = v.pointer("/error/message").or_else(|| v.get("message"))?;
            // DeepSeek quotes the end of a refused key: it stays out of the window.
            m.as_str().map(|m| m.split("Your api key").next().unwrap_or(m).trim_end_matches([',', ' ']).to_string())
        });
    let first_line = || {
        let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or(text).trim();
        let mut short: String = line.chars().take(140).collect();
        if line.chars().count() > 140 {
            short.push('…');
        }
        short
    };
    match (status, message) {
        (Some(s), Some(m)) => format!("HTTP {s}: {}", m.chars().take(120).collect::<String>()),
        (Some(s), None) => format!("HTTP {s}"),
        (None, Some(m)) => m.chars().take(140).collect(),
        (None, None) => first_line(),
    }
}

#[cfg(test)]
mod error_tests {
    use super::short_ai_error;

    #[test]
    fn a_provider_error_keeps_its_status_and_message() {
        let text = "Web call failed for model 'deepseek-flash (adapter: DeepSeek)'.\nCause: Request failed with status code '402 Payment Required'. Response body:\n{\"error\":{\"message\":\"Insufficient Balance\",\"type\":\"unknown_error\"}}";
        assert_eq!(short_ai_error(text), "HTTP 402 Payment Required: Insufficient Balance");
        assert_eq!(short_ai_error("OpenRouter stalled for 60 s"), "OpenRouter stalled for 60 s");
        let stream = "Web stream error for model 'meta/muse-ember-1.1:free (adapter: OpenRouter)'.\nCause: HTTP error.\nStatus: 401 Unauthorized\nBody: {\"error\":{\"message\":\"Missing Authentication header\",\"code\":401}}";
        assert_eq!(short_ai_error(stream), "HTTP 401 Unauthorized: Missing Authentication header");
    }
}
