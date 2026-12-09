pub mod mcp;
pub mod prompt_cache;
pub mod router;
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
use tokio::sync::mpsc;

/// Unified Layer 4 Cloud AI Integration, KV-Cache Prefix Manager, 2-Tier Router, and Embedded MCP Hub.
pub struct AiBridge {
    pub cache: PromptCacheManager,
    pub router: TwoTierModelRouter,
    pub transport: SharedAiTransport,
    pub mcp: McpClientHub,
}

impl AiBridge {
    pub fn new() -> Result<Self> {
        let transport = SharedAiTransport::new()?;
        let mcp = McpClientHub::new(transport.http_client());
        Ok(Self {
            cache: PromptCacheManager::new(),
            router: TwoTierModelRouter::new(None),
            transport,
            mcp,
        })
    }

    /// Routes and streams a full OpenUI Lang synthesis or evolution directly into `HostCore`,
    /// returning the `RouteSelection` and line count committed.
    pub async fn stream_intent_into_host(
        &self,
        host: &mut HostCore,
        prompt: &str,
        force_deep_tier: bool,
    ) -> Result<(RouteSelection, usize)> {
        let has_existing = host.arena().root.is_some();
        let route = self
            .router
            .route(prompt, has_existing, force_deep_tier, &host.vault);

        host.chrome.active_provider = format!("{} ({})", route.provider.name(), route.model_id);
        host.chrome.active_model_tier = route.tier.label().to_string();
        host.chrome.stream_active = true;

        let existing_dsl = if has_existing {
            Some(host.dsl_transcript.clone())
        } else {
            None
        };

        let (tx, mut rx) = mpsc::channel::<AiStreamPacket>(64);
        let route_clone = route.clone();
        let prompt_owned = prompt.to_string();

        // Stream chunks while incrementally patching the SlotMap line-by-line!
        self.transport
            .stream_openui(
                &route_clone,
                &self.cache,
                &prompt_owned,
                existing_dsl.as_deref(),
                tx,
            )
            .await?;

        let mut committed_patches = 0usize;
        while let Some(pkt) = rx.recv().await {
            match pkt {
                AiStreamPacket::Started { .. } => {}
                AiStreamPacket::FirstToken { ttft_ms } => {
                    host.chrome.last_ttft_ms = ttft_ms;
                }
                AiStreamPacket::TextDelta { chunk } => {
                    committed_patches += host.ingest_stream_chunk(&chunk).len();
                }
                AiStreamPacket::Finished { tok_per_sec, .. } => {
                    host.chrome.stream_tok_per_sec = tok_per_sec;
                    committed_patches += host.finalize_stream().len();
                }
            }
        }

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
