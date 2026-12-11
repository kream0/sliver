pub mod mcp;
pub mod prompt_cache;
pub mod router;
pub mod sources;
pub mod transport;

pub use mcp::{
    McpClientHub, McpInvocationOutcome, McpServerConfig, McpToolDescriptor,
    read_live_linux_host_telemetry,
};
pub use prompt_cache::{PromptCacheManager, PromptCacheStats};
pub use router::{
    AiProvider, ModelTier, RouteSelection, TwoTierModelRouter, model_for_provider_and_tier,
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
    pub prompt: String,
    pub existing_dsl: Option<String>,
    transport: SharedAiTransport,
    cache: Arc<PromptCacheManager>,
}

impl PreparedStream {
    /// Streams the answer onto `tx`. Returns when the model ends, fails, or `tx` has no receiver.
    pub async fn run(self, tx: mpsc::Sender<AiStreamPacket>) -> Result<()> {
        self.transport
            .stream_openui(
                &self.route,
                &self.cache,
                &self.prompt,
                self.existing_dsl.as_deref(),
                tx,
            )
            .await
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
        force_deep_tier: bool,
    ) -> PreparedStream {
        // A workspace without `root` (a repair round) still sends its source to the model.
        let has_existing = host.arena().root.is_some() || !host.dsl_transcript.trim().is_empty();
        let route = self
            .router
            .route(prompt, has_existing, force_deep_tier, &host.vault);

        host.chrome.active_provider = format!("{} ({})", route.provider.name(), route.model_id);
        host.chrome.active_model_tier = route.tier.label().to_string();
        host.chrome.stream_active = true;

        PreparedStream {
            route,
            prompt: prompt.to_string(),
            // The current state, one statement per name: the raw transcript holds every old
            // version of each name, and the model may rebuild from a stale one.
            existing_dsl: has_existing.then(|| {
                let folded = host.arena().canonical_source();
                // `SLIVER_CONTEXT=transcript` restores the old context, for A/B evaluations.
                let raw = std::env::var("SLIVER_CONTEXT").is_ok_and(|v| v == "transcript");
                if raw || folded.trim().is_empty() { host.dsl_transcript.clone() } else { folded }
            }),
            transport: self.transport.clone(),
            cache: Arc::clone(&self.cache),
        }
    }

    /// Applies one stream packet to the host and returns the number of AST patches it committed.
    pub fn apply_stream_packet(host: &mut HostCore, pkt: AiStreamPacket) -> usize {
        match pkt {
            AiStreamPacket::Started { .. } => 0,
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
        force_deep_tier: bool,
    ) -> Result<(RouteSelection, usize)> {
        let job = self.prepare_stream(host, prompt, force_deep_tier);
        let route = job.route.clone();
        let (tx, mut rx) = mpsc::channel::<AiStreamPacket>(64);

        // The producer and the consumer run concurrently: the channel holds 64 packets, so a
        // producer awaited to completion before the first `recv` blocks forever on a long answer.
        // The producer owns `tx`; when it returns, `tx` drops and `recv` ends the consumer loop.
        let producer = job.run(tx);
        let consumer = async {
            let mut committed_patches = 0usize;
            while let Some(pkt) = rx.recv().await {
                committed_patches += Self::apply_stream_packet(host, pkt);
            }
            committed_patches
        };

        let (produced, committed_patches) = tokio::join!(producer, consumer);
        host.chrome.stream_active = false;
        produced?;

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

        let fast = router.route("tweak filter slider color", true, false, &vault);
        assert_eq!(fast.tier, ModelTier::Fast);

        let deep = router.route(
            "architect a multi-panel quant orderbook analytics workspace",
            false,
            false,
            &vault,
        );
        assert_eq!(deep.tier, ModelTier::Deep);
    }

    #[tokio::test]
    async fn streams_progressive_openui_and_gates_mutating_mcp_tools() {
        let mut host = HostCore::new_in_memory().unwrap();
        let mut bridge = AiBridge::new().unwrap();

        let (_route, patches) = bridge
            .stream_intent_into_host(&mut host, "build quant market orderbook", false)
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
