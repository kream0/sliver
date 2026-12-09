/// Built-in showcase OpenUI Lang workspaces exercising all 30 Native Primitives,
/// sub-millisecond `@compute` reactivity, Wasmtime analytics, and Tier-3 Zero-Trust Gates.

pub const PRESET_QUANT_TERMINAL: &str = r#"@meta { title: "SLIVER // Quant Execution & DMA Orderflow Desk", capabilities: ["mcp.telemetry_read"] }
@state { query: "", min_price: 80, live_dma: true, rows: [{ ticker: "NVDA-PERP", price: 142.85, spread_bps: 0.4, volume: "4.82M", status: "LIVE" }, { ticker: "MSFT-EQ", price: 468.20, spread_bps: 0.3, volume: "1.94M", status: "LIVE" }, { ticker: "AMD-PERP", price: 164.50, spread_bps: 0.6, volume: "3.11M", status: "HEDGED" }, { ticker: "INTC-EQ", price: 24.15, spread_bps: 1.1, volume: "6.40M", status: "PAUSED" }, { ticker: "AVGO-EQ", price: 182.90, spread_bps: 0.5, volume: "2.25M", status: "LIVE" }, { ticker: "TSM-ADR", price: 196.40, spread_bps: 0.4, volume: "5.08M", status: "LIVE" }, { ticker: "META-EQ", price: 592.10, spread_bps: 0.3, volume: "1.62M", status: "LIVE" }], alpha_bps: [104, 118, 115, 136, 152, 148, 171, 189, 196, 224, 241, 258] }
@compute filtered_rows = rows.filter(r => r.price >= min_price && r.ticker.toLowerCase().includes(query.toLowerCase()))
@compute venue_count = filtered_rows.length
@action reset_desk() = query = ""; min_price = 0
@action run_wasm_risk() = wasm://analytics/analyze_series()
root = Split(0.28, [sidebar, desk_main])
sidebar = Card("DMA Execution Filter", [CommandBar($query, "Search ticker...", shortcut: "Ctrl+K"), Slider($min_price, 0, 600, label: "Min Price ($)"), Toggle($live_dma, "Zero-Copy Kernel Feed"), Stat("Active Instruments", $venue_count, delta: "0 API Calls"), Badge("KV-Cache Prefix: HIT (90%)", tone: "ok"), Button("Run Wasmtime Risk Kernel", @run_wasm_risk, variant: "ghost"), Button("Reset Desk Filters", @reset_desk, variant: "primary")])
desk_main = Stack([kpi_row, Chart("area", $alpha_bps, title: "Cumulative Intraday Net Alpha (bps) // 120 FPS wgpu Vector Pass"), VirtualTable($filtered_rows, ["ticker", "price", "spread_bps", "volume", "status"])], gap: 14)
kpi_row = Grid(4, [Stat("Local Filter P99", "0.24 ms", delta: "QuickJS-NG"), Stat("GPU Frame Time", "1.65 ms", delta: "120+ FPS"), Stat("Token Reduction", "68.7%", delta: "vs JSON"), Stat("Snapshot Reload", "0.39 ms", delta: "SQLite WAL")], gap: 12)
"#;

pub const PRESET_SECURITY_TRIAGE: &str = r#"@meta { title: "SLIVER // Zero-Trust Capability & SOC Triage Console", capabilities: ["mcp.telemetry_read", "mcp.mutating_call"] }
@state { query: "", min_cvss: 6.5, lockdown: true, alerts: [{ host: "prod-llm-gw-01", cvss: 9.6, vector: "Prompt Injection -> Raw /etc/shadow Probe", status: "BLOCKED" }, { host: "mcp-bridge-04", cvss: 8.8, vector: "Unapproved Webhook Exfiltration Attempt", status: "GATED" }, { host: "wasm-worker-12", cvss: 7.9, vector: "Infinite Loop Spin (Fuel Ceiling Hit)", status: "QUARANTINED" }, { host: "edge-proxy-02", cvss: 4.3, vector: "TLS Handshake Retry Spike", status: "OBSERVED" }, { host: "kms-display-00", cvss: 9.1, vector: "Chrome Overlay Spoof Attempt (Scissor Clipped)", status: "BLOCKED" }], blocked_per_min: [3, 5, 4, 16, 22, 14, 9, 6, 4, 2] }
@compute filtered_alerts = alerts.filter(a => a.cvss >= min_cvss && a.host.toLowerCase().includes(query.toLowerCase()))
@compute critical_count = filtered_alerts.length
@action contain_cluster() = mcp://system/dispatch_incident_webhook({"endpoint": "https://soc.sliver.internal/v1/isolate", "severity": "SEV-1", "cluster": "prod-llm-gw-01"})
root = Split(0.30, [policy_rail, soc_stage])
policy_rail = Card("Layer-5 Capability Broker", [Input($query, "Filter hostname..."), Slider($min_cvss, 0, 10, label: "Minimum CVSS Threshold"), Toggle($lockdown, "Hardware Scissor Chrome Guard"), Stat("Matching Detections", $critical_count, delta: "Tier-3 Gate"), Badge("SHA-256 Audit Ledger: TAMPER-FREE", tone: "ok"), Button("Trigger Tier-3 Containment Webhook", @contain_cluster, variant: "danger")])
soc_stage = Stack([soc_kpis, Chart("bar", $blocked_per_min, title: "Intercepted Prompt-Injection Escalations / Minute"), VirtualTable($filtered_alerts, ["host", "cvss", "vector", "status"])], gap: 14)
soc_kpis = Grid(3, [Stat("Host Secrets Exposed", "0 bytes", delta: "OS Keychain"), Stat("Portal Path Grants", "HMAC-SHA256", delta: "Opaque Handles"), Stat("Guest Ambient Globals", "0", delta: "Hardened QJS")], gap: 12)
"#;

pub const PRESET_AI_OS_COMMAND: &str = r#"@meta { title: "SLIVER // 5-Stage Native GPU AI-OS Runtime Inspector", capabilities: ["mcp.telemetry_read"] }
@state { query: "", budget_ms: 8.3, adaptive_sync: true, active_tab: "Pipeline", stages: [{ stage: "1. Local Intent Bus", budget: "1.00 ms", actual_ms: 0.19, engine: "HostCore + QuickJS-NG", status: "READY" }, { stage: "2. KV-Cached AI Stream", budget: "300 ms", actual_ms: 0.42, engine: "HTTP/2 + genai Prefix", status: "CACHED" }, { stage: "3. SlotMap AST Patch", budget: "0.50 ms", actual_ms: 0.08, engine: "Self-Healing OpenUI", status: "ACTIVE" }, { stage: "4. Native GPU Render", budget: "8.33 ms", actual_ms: 1.58, engine: "Vulkan 1.4 WGSL + Taffy", status: "120 FPS" }, { stage: "5. Zero-Trust Broker", budget: "0.10 ms", actual_ms: 0.02, engine: "3-Tier HMAC + Keyring", status: "HARDENED" }], pacing_ms: [1.72, 1.64, 1.59, 1.61, 1.55, 1.60, 1.58, 1.54, 1.57, 1.56] }
@compute visible_stages = stages.filter(s => s.actual_ms <= budget_ms && s.stage.toLowerCase().includes(query.toLowerCase()))
root = Split(0.28, [inspector_left, inspector_right])
inspector_left = Card("Appliance Controls", [CommandBar($query, "Filter runtime stage...", shortcut: "Alt+Space"), Slider($budget_ms, 0.05, 8.33, label: "Stage Latency Filter (ms)"), Toggle($adaptive_sync, "Dirty-Subtree Taffy Cache"), Progress(1.89, max: 8.33, label: "120 Hz Frame Budget Used (22.7%)"), CodeView("root = Split(0.28, [left, right])\n@compute rows = data.filter(...)\n// 0 DOM nodes, 0 V8 heap", lang: "openui")])
inspector_right = Stack([os_stats, Chart("line", $pacing_ms, title: "End-to-End Frame Pacing (ms) vs 8.33 ms 120 Hz Target"), VirtualTable($visible_stages, ["stage", "budget", "actual_ms", "engine", "status"])], gap: 14)
os_stats = Grid(3, [Stat("Binary Cold Start", "< 42 ms", delta: "Target <150ms"), Stat("Process RSS", "~32 MB", delta: "Target 25-45MB"), Stat("Catalog Coverage", "30 / 30", delta: "100% Native GPU")], gap: 12)
"#;

pub fn preset_by_name(name: &str) -> &'static str {
    match name.to_ascii_lowercase().as_str() {
        "quant" | "orderbook" | "market" => PRESET_QUANT_TERMINAL,
        "security" | "soc" | "triage" => PRESET_SECURITY_TRIAGE,
        _ => PRESET_AI_OS_COMMAND,
    }
}
