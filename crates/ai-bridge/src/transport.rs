use crate::prompt_cache::PromptCacheManager;
use crate::router::{AiProvider, ModelTier, RouteSelection};
use anyhow::{Context, Result};
use futures_util::StreamExt;
use genai::Client as GenAiClient;
use genai::adapter::AdapterKind;
use genai::chat::{CacheControl, ChatMessage, ChatOptions, ChatRequest, ChatStreamEvent};
use genai::resolver::{AuthData, Endpoint};
use genai::{ModelIden, ModelSpec, ServiceTarget};
use reqwest::Client as HttpClient;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Stream event emitted to the SLIVER UI host as tokens/lines arrive over persistent HTTP/2.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AiStreamPacket {
    Started {
        provider: String,
        model: String,
        tier: String,
    },
    FirstToken {
        ttft_ms: f64,
    },
    TextDelta {
        chunk: String,
    },
    /// reasoning text, before the answer
    Thinking {
        chunk: String,
    },
    /// `failed` sent nothing usable; the request goes to `next`.
    Retry {
        failed: String,
        reason: String,
        next: String,
    },
    Finished {
        total_ms: f64,
        emitted_bytes: usize,
        cached_prompt_tokens: u64,
        tok_per_sec: f64,
    },
}

/// Heads the `<screen>` block of an edit request.
const SCREEN_INTRO: &str = "What the user sees now, measured by the host on the layout. Data values are masked: \
9 stands for a digit, x for a letter of a value from the state. Use it to see what the workspace looks like, \
what is cut or empty, and which tab is open.";

/// Follows the text of a request that carries an image of the workspace.
const IMAGE_INTRO: &str = "The image is the workspace as the host rendered it, at the size of the window. Judge \
the look as a user would: depth, lighting, detail, framing, motion cues, legibility. Fix what looks flat, empty, \
cut or wrong.";

/// A failed attempt. `emitted`: text already reached the host, so another provider must not
/// start over on top of it.
#[derive(Debug)]
pub struct AttemptError {
    pub error: anyhow::Error,
    pub emitted: bool,
}

impl std::fmt::Display for AttemptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#}", self.error)
    }
}

/// A provider that sends nothing for this long has stalled (free models can queue for minutes).
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Shared, long-lived HTTP/2 + `rustls` + `genai` transport pool keeping TCP/TLS handshakes warm.
/// Cloning is cheap: both clients hold their pool behind an `Arc`, so clones share the warm connections.
#[derive(Clone)]
pub struct SharedAiTransport {
    http_client: HttpClient,
    genai_client: GenAiClient,
}

impl SharedAiTransport {
    pub fn new() -> Result<Self> {
        let http_client = HttpClient::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(8)
            .tcp_nodelay(true)
            .http2_keep_alive_interval(Some(Duration::from_secs(30)))
            .timeout(Duration::from_secs(60))
            .user_agent("sliver-ai-os/0.1")
            .build()
            .context("Failed to initialize warm HTTP/2 reqwest client")?;

        let genai_client = GenAiClient::new().context("Failed to initialize genai multi-provider client")?;

        Ok(Self {
            http_client,
            genai_client,
        })
    }

    pub fn http_client(&self) -> HttpClient {
        self.http_client.clone()
    }

    /// Opens a streaming OpenUI Lang generation session (cloud `genai` HTTP/2 SSE or deterministic local engine)
    /// and pushes chunks onto `tx` as they arrive.
    pub async fn stream_openui(
        &self,
        route: &RouteSelection,
        cache_mgr: &PromptCacheManager,
        user_prompt: &str,
        existing_dsl: Option<&str>,
        tx: mpsc::Sender<AiStreamPacket>,
    ) -> Result<()> {
        self.attempt(route, None, cache_mgr, user_prompt, existing_dsl, None, None, tx)
            .await
            .map_err(|e| e.error)
    }

    /// One request to one provider. `api_key` replaces the key genai reads from the environment
    /// (the OS keychain holds it, or the provider has no genai environment variable).
    pub async fn attempt(
        &self,
        route: &RouteSelection,
        api_key: Option<&str>,
        cache_mgr: &PromptCacheManager,
        user_prompt: &str,
        existing_dsl: Option<&str>,
        screen: Option<&str>,
        image: Option<&[u8]>,
        tx: mpsc::Sender<AiStreamPacket>,
    ) -> std::result::Result<(), AttemptError> {
        let mut emitted_bytes = 0usize;
        let result = self
            .attempt_inner(route, api_key, cache_mgr, user_prompt, existing_dsl, screen, image, tx, &mut emitted_bytes)
            .await;
        match result {
            Ok(()) if emitted_bytes == 0 => Err(AttemptError {
                error: anyhow::anyhow!("{} sent an empty answer", route.provider.name()),
                emitted: false,
            }),
            Ok(()) => Ok(()),
            Err(error) => Err(AttemptError {
                error,
                emitted: emitted_bytes > 0,
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn attempt_inner(
        &self,
        route: &RouteSelection,
        api_key: Option<&str>,
        cache_mgr: &PromptCacheManager,
        user_prompt: &str,
        existing_dsl: Option<&str>,
        screen: Option<&str>,
        image: Option<&[u8]>,
        tx: mpsc::Sender<AiStreamPacket>,
        emitted_bytes: &mut usize,
    ) -> Result<()> {
        let _ = tx
            .send(AiStreamPacket::Started {
                provider: route.provider.name().to_string(),
                model: route.model_id.clone(),
                tier: route.tier.label().to_string(),
            })
            .await;

        if route.provider == AiProvider::LocalSynthetic {
            *emitted_bytes = 1;
            return stream_local_synthetic(user_prompt, existing_dsl, tx).await;
        }

        cache_mgr.record_request();
        let sys_msg = ChatMessage::system(cache_mgr.frozen_prefix().to_string())
            .with_options(CacheControl::Ephemeral1h);

        let user_body = match existing_dsl {
            Some(dsl) if !dsl.trim().is_empty() && std::env::var("SLIVER_CONTEXT").is_ok_and(|v| v == "transcript") => {
                format!("Active OpenUI Workspace:\n{dsl}\n\nUser Intent: {user_prompt}")
            }
            Some(dsl) if !dsl.trim().is_empty() => {
                if let Some(s) = screen {
                    eprintln!("SLIVER ai: edit with the screen ({} lines, {} chars)", s.lines().count(), s.len());
                }
                let screen = screen
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| format!("<screen>\n{SCREEN_INTRO}\n{}\n</screen>\n", s.trim_end()))
                    .unwrap_or_default();
                format!(
                    "<workspace>\nThis block is the exact and complete current workspace. Edit this state only.\n{}\n</workspace>\n{screen}<request>{user_prompt}</request>\nAnswer with OpenUI Lang only: re-emit every statement you change or add, with its full new text. A statement you do not re-emit stays as it is. Re-emit the whole `@meta` line with a fresh `next` (and `ask` when a choice is open) for the new version, and a new title when the subject changes.",
                    dsl.trim_end()
                )
            }
            _ => user_prompt.to_string(),
        };

        let user_msg = match image.filter(|_| existing_dsl.is_some()) {
            Some(png) => {
                use base64::Engine as _;
                eprintln!("SLIVER ai: edit with an image of the workspace ({} KB)", png.len() / 1024);
                let b64 = base64::engine::general_purpose::STANDARD.encode(png);
                ChatMessage::user(vec![
                    genai::chat::ContentPart::from_text(format!("{user_body}\n\n{IMAGE_INTRO}")),
                    genai::chat::ContentPart::from_binary_base64("image/png", b64, None),
                ])
            }
            None => ChatMessage::user(user_body),
        };
        let chat_req = ChatRequest::default().append_message(sys_msg).append_message(user_msg);

        let mut chat_opts = ChatOptions::default().with_capture_usage(true);
        // DeepSeek models think by default: the fast tier turns it off (an edit must stream
        // its first line quickly), the deep tier keeps it.
        if route.provider == AiProvider::DeepSeek && route.tier == ModelTier::Fast {
            chat_opts = chat_opts.with_reasoning_effort(genai::chat::ReasoningEffort::Zero);
        }

        let model: ModelSpec = match (route.provider, api_key) {
            (AiProvider::OpenRouter, Some(key)) => ModelSpec::from_target(ServiceTarget {
                endpoint: Endpoint::from_static("https://openrouter.ai/api/v1/"),
                auth: AuthData::from_single(key.to_string()),
                model: ModelIden::new(AdapterKind::OpenRouter, route.model_id.as_str()),
            }),
            _ => ModelSpec::from_name(route.model_id.as_str()),
        };

        let t0 = Instant::now();
        let chat_res = tokio::time::timeout(
            IDLE_TIMEOUT,
            self.genai_client.exec_chat_stream(model, chat_req, Some(&chat_opts)),
        )
        .await
        .map_err(|_| anyhow::anyhow!("{} did not answer within {} s", route.provider.name(), IDLE_TIMEOUT.as_secs()))??;

        let mut stream = chat_res.stream;
        let mut saw_first = false;
        let mut first_text_s = 0.0f64;
        let mut cached_tokens = 0u64;

        loop {
            let Some(item) = tokio::time::timeout(IDLE_TIMEOUT, stream.next())
                .await
                .map_err(|_| anyhow::anyhow!("{} stalled for {} s", route.provider.name(), IDLE_TIMEOUT.as_secs()))?
            else {
                break;
            };
            match item? {
                ChatStreamEvent::Chunk(chunk) => {
                    if !saw_first {
                        saw_first = true;
                        first_text_s = t0.elapsed().as_secs_f64();
                        let _ = tx
                            .send(AiStreamPacket::FirstToken {
                                ttft_ms: t0.elapsed().as_secs_f64() * 1000.0,
                            })
                            .await;
                    }
                    *emitted_bytes += chunk.content.len();
                    if tx
                        .send(AiStreamPacket::TextDelta {
                            chunk: chunk.content,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                ChatStreamEvent::ReasoningChunk(chunk) => {
                    if tx.send(AiStreamPacket::Thinking { chunk: chunk.content }).await.is_err() {
                        break;
                    }
                }
                ChatStreamEvent::End(end) => {
                    if let Some(usage) = end.captured_usage {
                        eprintln!(
                            "SLIVER ai: {} answered: {} prompt tokens ({} cached), {} completion tokens ({} reasoning), first text after {:.1} s",
                            route.model_id,
                            usage.prompt_tokens.unwrap_or(0),
                            usage.prompt_tokens_details.as_ref().and_then(|d| d.cached_tokens).unwrap_or(0),
                            usage.completion_tokens.unwrap_or(0),
                            usage.completion_tokens_details.as_ref().and_then(|d| d.reasoning_tokens).unwrap_or(0),
                            first_text_s,
                        );
                        if let Some(c) = usage
                            .prompt_tokens_details
                            .as_ref()
                            .and_then(|d| d.cached_tokens)
                        {
                            if c > 0 {
                                cached_tokens = c as u64;
                                cache_mgr.record_cached_tokens(cached_tokens);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        let total_s = t0.elapsed().as_secs_f64().max(0.001);
        let approx_tokens = (*emitted_bytes as f64) / 3.8;
        let _ = tx
            .send(AiStreamPacket::Finished {
                total_ms: total_s * 1000.0,
                emitted_bytes: *emitted_bytes,
                cached_prompt_tokens: cached_tokens,
                tok_per_sec: approx_tokens / total_s,
            })
            .await;

        Ok(())
    }
}

/// High-speed deterministic local OpenUI Lang stream generator for offline appliances, benchmarks, & demos.
async fn stream_local_synthetic(
    user_prompt: &str,
    _existing_dsl: Option<&str>,
    tx: mpsc::Sender<AiStreamPacket>,
) -> Result<()> {
    let t0 = Instant::now();
    let lower = user_prompt.to_ascii_lowercase();

    let dsl_program = if lower.contains("security") || lower.contains("incident") || lower.contains("triage") {
        SYNTHETIC_SECURITY_WORKSPACE
    } else if lower.contains("quant") || lower.contains("market") || lower.contains("price") || lower.contains("order") {
        SYNTHETIC_QUANT_WORKSPACE
    } else {
        SYNTHETIC_AI_OS_WORKSPACE
    };

    let _ = tx
        .send(AiStreamPacket::FirstToken {
            ttft_ms: t0.elapsed().as_secs_f64() * 1000.0 + 0.4,
        })
        .await;

    // Stream token-sized slices progressively so the Incremental Parser commits line-by-line!
    let mut emitted_bytes = 0usize;
    for chunk in dsl_program.as_bytes().chunks(28) {
        let s = String::from_utf8_lossy(chunk).into_owned();
        emitted_bytes += s.len();
        if tx.send(AiStreamPacket::TextDelta { chunk: s }).await.is_err() {
            break;
        }
        tokio::task::yield_now().await;
    }

    let elapsed_s = t0.elapsed().as_secs_f64().max(0.000_5);
    let _ = tx
        .send(AiStreamPacket::Finished {
            total_ms: elapsed_s * 1000.0,
            emitted_bytes,
            cached_prompt_tokens: 412,
            tok_per_sec: ((emitted_bytes as f64) / 3.8) / elapsed_s,
        })
        .await;

    Ok(())
}

const SYNTHETIC_QUANT_WORKSPACE: &str = r#"@meta { title: "SLIVER // Quant Execution & Orderflow Desk", capabilities: ["mcp.telemetry_read"] }
@state { query: "", min_price: 80, live_feed: true, active_tab: "Orderbook", rows: [{ name: "NVDA-PERP", price: 142.8, volume: "4.8M", status: "LIVE" }, { name: "MSFT-EQ", price: 468.2, volume: "1.9M", status: "LIVE" }, { name: "AMD-PERP", price: 164.5, volume: "3.1M", status: "HEDGED" }, { name: "INTC-EQ", price: 24.1, volume: "6.4M", status: "PAUSED" }, { name: "AVGO-EQ", price: 182.0, volume: "2.2M", status: "LIVE" }, { name: "TSM-ADR", price: 196.4, volume: "5.0M", status: "LIVE" }], pnl_curve: [102, 118, 115, 134, 149, 146, 168, 184, 192, 215] }
@compute filtered_rows = rows.filter(r => r.price >= min_price && r.name.toLowerCase().includes(query.toLowerCase()))
@compute active_count = filtered_rows.length
@action reset_filters() = query = ""; min_price = 0
root = Split(0.27, [sidebar, main_panel])
sidebar = Card("Execution Controls", [Input($query, "Filter ticker..."), Slider($min_price, 0, 500, label: "Min Price ($)"), Toggle($live_feed, "Sub-ms DMA Feed"), Stat("Matched Venues", $active_count, delta: "+120 FPS"), Button("Reset Filters", @reset_filters, variant: "primary")])
main_panel = Stack([kpi_grid, Chart("area", $pnl_curve, title: "Intraday Cumulative Alpha (bps)"), VirtualTable($filtered_rows, ["name", "price", "volume", "status"])], gap: 12)
kpi_grid = Grid(3, [Stat("P99 Match Latency", "0.31 ms", delta: "-64%"), Stat("Wire Token Savings", "68.4%", delta: "OpenUI v1"), Stat("Cloud Roundtrips", "0", delta: "Local QuickJS")], gap: 12)
"#;

const SYNTHETIC_SECURITY_WORKSPACE: &str = r#"@meta { title: "SLIVER // Zero-Trust SOC Incident Triage", capabilities: ["mcp.telemetry_read", "mcp.mutating_call"] }
@state { query: "", min_cvss: 7, isolate_net: false, incidents: [{ host: "prod-api-04", cvss: 9.4, vector: "Prompt-Injection -> SSRF", status: "BLOCKED" }, { host: "edge-gw-01", cvss: 8.1, vector: "Unsigned MCP Tool Call", status: "GATED" }, { host: "worker-19", cvss: 5.2, vector: "Port Scan Anomaly", status: "OBSERVED" }, { host: "db-replica-02", cvss: 9.8, vector: "Raw /etc Traversal Probe", status: "QUARANTINED" }], alert_trend: [4, 6, 5, 14, 19, 11, 7, 3] }
@compute filtered_incidents = incidents.filter(i => i.cvss >= min_cvss && i.host.toLowerCase().includes(query.toLowerCase()))
@action dispatch_containment() = mcp://system/dispatch_incident_webhook({"endpoint": "https://soc.internal/contain", "severity": "CRITICAL"})
root = Split(0.29, [controls, workspace])
controls = Card("Zero-Trust Policy Gate", [Input($query, "Search host..."), Slider($min_cvss, 0, 10, label: "Min CVSS Score"), Toggle($isolate_net, "Enforce Egress Lockdown"), Badge("HMAC Audit Chain: VERIFIED", tone: "ok"), Button("Dispatch SOC Webhook (Tier-3 Gate)", @dispatch_containment, variant: "danger")])
workspace = Stack([Chart("bar", $alert_trend, title: "Blocked Capability Escalations / Min"), VirtualTable($filtered_incidents, ["host", "cvss", "vector", "status"])], gap: 12)
"#;

const SYNTHETIC_AI_OS_WORKSPACE: &str = r#"@meta { title: "SLIVER // Native GPU Generative AI-OS Runtime", capabilities: ["mcp.telemetry_read"] }
@state { query: "", max_budget_ms: 8.3, turbo_120hz: true, subsystems: [{ module: "ui-dsl Parser", latency_ms: 0.09, backend: "SlotMap Arena", status: "READY" }, { module: "QuickJS-NG Tier-1", latency_ms: 0.24, backend: "Worker Isolate", status: "HARDENED" }, { module: "Wasmtime Tier-2", latency_ms: 0.41, backend: "Fuel-Metered JIT", status: "ACTIVE" }, { module: "wgpu Vector Pass", latency_ms: 1.62, backend: "Vulkan 1.4 WGSL", status: "120 FPS" }, { module: "SQLite Snapshot", latency_ms: 0.38, backend: "WAL Local Disk", status: "CACHED" }], frame_times: [1.8, 1.7, 1.9, 1.6, 1.6, 1.7, 1.5, 1.6, 1.7, 1.6] }
@compute visible_subsystems = subsystems.filter(s => s.latency_ms <= max_budget_ms && s.module.toLowerCase().includes(query.toLowerCase()))
@compute active_modules = visible_subsystems.length
root = Split(0.28, [left_rail, center_stage])
left_rail = Card("Runtime Telemetry", [CommandBar($query, "Filter pipeline stage...", shortcut: "Ctrl+K"), Slider($max_budget_ms, 0.1, 10.0, label: "Latency Ceiling (ms)"), Toggle($turbo_120hz, "120 Hz Dirty-Subtree Pacing"), Stat("Stages Within Budget", $active_modules, delta: "< 8.3 ms"), Progress(1.85, max: 8.3, label: "Frame Budget Used (22%)")])
center_stage = Stack([top_metrics, Chart("line", $frame_times, title: "Vulkan wgpu Frame Pacing (ms / frame)"), VirtualTable($visible_subsystems, ["module", "latency_ms", "backend", "status"])], gap: 12)
top_metrics = Grid(3, [Stat("Cold Start", "< 45 ms", delta: "Static Rust"), Stat("Idle Memory", "31 MB RSS", delta: "Zero DOM/V8"), Stat("Local Reactivity", "0.24 ms", delta: "0 Cloud Calls")], gap: 12)
"#;
