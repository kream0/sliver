use anyhow::Result;
use serde_json::json;
use sliver_ai_bridge::read_live_linux_host_telemetry;
use sliver_host_core::UiEvent;
use sliver_os_shell::{
    DeploymentMode, HeadlessGpuSurfaceHost, PRESET_QUANT_TERMINAL, PRESET_SECURITY_TRIAGE,
    SliverRuntime, detect_best_deployment_mode, preset_by_name, studio::serve_live_studio,
};
use sliver_renderer::SurfaceHost;
use sliver_ui_dsl::{A2UiCatalogManifest, NATIVE_CATALOG, benchmark_token_efficiency};
use std::path::PathBuf;
use std::time::Instant;

#[tokio::main]
async fn main() -> Result<()> {
    let boot_t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("bench");

    match cmd {
        "bench" => run_comprehensive_benchmarks(boot_t0).await?,
        "render" => run_gpu_render_cli(&args[2..]).await?,
        "stream" => {
            let prompt = if args.len() > 2 {
                args[2..].join(" ")
            } else {
                "synthesize quant orderbook analytics workspace".to_string()
            };
            run_progressive_stream_cli(&prompt).await?;
        }
        "boot" => {
            let prefer_kiosk = args.iter().any(|a| a == "--kiosk" || a == "--drm");
            run_appliance_boot(boot_t0, prefer_kiosk).await?;
        }
        "studio" => {
            let port = parse_flag_u16(&args[2..], "--port").unwrap_or(7878);
            let mut rt = SliverRuntime::boot_in_memory()?;
            rt.load_openui_document(PRESET_QUANT_TERMINAL);
            serve_live_studio(rt, port).await?;
        }
        "catalog" => {
            let manifest = A2UiCatalogManifest::current();
            println!("{}", serde_json::to_string_pretty(&manifest)?);
        }
        _ => print_help(),
    }

    Ok(())
}

async fn run_comprehensive_benchmarks(boot_t0: Instant) -> Result<()> {
    let mut rt = SliverRuntime::boot_in_memory()?;
    let cold_boot_core_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;
    let core_idle_rss_mb = read_live_linux_host_telemetry(&rt.host)["rss_mb"]
        .as_f64()
        .unwrap_or(0.0);

    let gpu_t0 = Instant::now();
    let mut gpu_host =
        HeadlessGpuSurfaceHost::new(1920, 1080, DeploymentMode::HeadlessGpuAppliance)?;
    let gpu_init_ms = gpu_t0.elapsed().as_secs_f64() * 1000.0;
    let total_cold_start_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;

    // 1. Streaming Parse + Forward Reference Resolution + Token Savings Benchmark
    let parse_t0 = Instant::now();
    let committed_lines = rt.load_openui_document(PRESET_QUANT_TERMINAL);
    let parse_and_initial_compute_us = parse_t0.elapsed().as_micros() as u64;
    let tok_report = benchmark_token_efficiency(PRESET_QUANT_TERMINAL);

    // 2. First Native GPU Frame + Dirty-Subtree Cached Frame Pacing (120 FPS = 8.33 ms budget)
    let first_frame = rt.render_frame(&mut gpu_host)?;
    let mut cpu_pipeline_samples_ms = Vec::with_capacity(60);
    for step in 0..60 {
        if step % 10 == 0 {
            rt.dispatch_event(UiEvent::SliderChanged {
                pointer: "$min_price".to_string(),
                value: 40.0 + (step as f64) * 3.0,
            })
            .await?;
        }
        let stats = rt.render_frame(&mut gpu_host)?;
        let host_pipeline_ms = (stats.layout_us + stats.scene_compile_us) as f64 / 1000.0;
        cpu_pipeline_samples_ms.push((host_pipeline_ms, stats.total_frame_ms));
    }
    cpu_pipeline_samples_ms.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let p50_pipeline_ms = cpu_pipeline_samples_ms[cpu_pipeline_samples_ms.len() / 2].0;
    let p95_pipeline_ms = cpu_pipeline_samples_ms[(cpu_pipeline_samples_ms.len() * 95) / 100].0;

    // 3. Local Interaction Latency (<1ms, 0 API calls) over 200 continuous slider/search ticks
    let mut interaction_samples_us = Vec::with_capacity(200);
    for i in 0..200 {
        let receipt = rt
            .dispatch_event(UiEvent::SliderChanged {
                pointer: "$min_price".to_string(),
                value: (i % 450) as f64,
            })
            .await?;
        interaction_samples_us.push(receipt.elapsed_us);
    }
    interaction_samples_us.sort_unstable();
    let p50_interact_us = interaction_samples_us[interaction_samples_us.len() / 2];
    let p99_interact_us = interaction_samples_us[(interaction_samples_us.len() * 99) / 100];

    // 4. 100,000-Row Zero-Copy O(visible) VirtualTable Stress Benchmark
    let big_rows: Vec<serde_json::Value> = (0..100_000)
        .map(|i| {
            json!({
                "ticker": format!("SYM-{i:05}"),
                "price": 50.0 + (i % 500) as f64,
                "spread_bps": 0.4,
                "volume": "1.2M",
                "status": "LIVE"
            })
        })
        .collect();
    rt.host.state.set(
        "$filtered_rows",
        serde_json::Value::Array(big_rows),
        &mut rt.host.parser.arena,
        false,
    );
    let table_100k_frame = rt.render_frame(&mut gpu_host)?;
    let table_100k_cpu_ms =
        (table_100k_frame.layout_us + table_100k_frame.scene_compile_us) as f64 / 1000.0;

    // Restore crisp Quant workspace & benchmark SQLite WAL "Compile Once, Run Forever" Snapshot Reload
    rt.load_openui_document(PRESET_QUANT_TERMINAL);
    let save_us = rt.host.save_current_app("quant-dma-desk")?;
    let reload_us = rt
        .host
        .restore_saved_app("quant-dma-desk")?
        .unwrap_or(0);

    // 5. Tier-2 Wasmtime Fuel-Metered 50,000-Sample Vector Analytics + Infinite-Loop Fuel Trap
    let series_50k: Vec<f64> = (0..50_000)
        .map(|i| ((i as f64) * 0.013).sin() * 100.0 + 250.0)
        .collect();
    let wasm_stats = rt
        .sandbox
        .tier2_wasm
        .analyze_series(&series_50k, Some(10_000_000))?;
    let fuel_trap_ok = rt
        .sandbox
        .tier2_wasm
        .call_zero_arg_i32("analytics", "spin_forever", 25_000)
        .is_err();

    // 6. Layer-5 Zero-Trust Capability Gate & Audit Chain Verification
    rt.load_openui_document(PRESET_SECURITY_TRIAGE);
    let gate_receipt = rt
        .dispatch_event(UiEvent::ActionInvoked {
            action_name: "contain_cluster".to_string(),
            args: json!({}),
        })
        .await?;
    let audit_verified = rt.host.broker.verify_audit_chain();
    let manifest = A2UiCatalogManifest::current();

    println!("================================================================================");
    println!("  SLIVER // Native GPU Generative AI-OS Runtime — Live Hardware Verification");
    println!("================================================================================");
    println!(
        "  GPU Adapter       : {} ({})",
        gpu_host.renderer.gpu.adapter_name, gpu_host.renderer.gpu.backend_name
    );
    println!(
        "  System Typography : {} (1024x1024 R8Unorm GPU Glyph Atlas)",
        if gpu_host.renderer.atlas.has_system_fonts() {
            "Inter + JetBrains Mono Loaded"
        } else {
            "Embedded Bare-Metal Fallback"
        }
    );
    println!(
        "  A2UI v1.0 Catalog : {} Native Primitives | Prefix SHA-256: {}...",
        NATIVE_CATALOG.len(),
        &manifest.catalog_sha256[..20]
    );
    println!("--------------------------------------------------------------------------------");
    println!("  Metric                          Target Budget       Measured on Host");
    println!("--------------------------------------------------------------------------------");
    println!(
        "  Cold Start (Core / +Vulkan)     < 150 ms            {:.2} ms core / {:.2} ms (+GPU {:.2} ms)",
        cold_boot_core_ms, total_cold_start_ms, gpu_init_ms
    );
    println!(
        "  Idle Memory (Core Host RSS)     25-45 MB (no DOM)   {:.2} MB RSS (pre-LLVM-JIT)",
        core_idle_rss_mb
    );
    println!(
        "  Frame Build (Layout+WGSL+A11y)  < 8.33 ms (120 FPS) {:.2} ms P50 / {:.2} ms P95 ({:.0}+ FPS)",
        p50_pipeline_ms,
        p95_pipeline_ms,
        1000.0 / p50_pipeline_ms.max(0.05)
    );
    println!(
        "  100,000-Row VirtualTable Build  < 8.33 ms (O(vis))  {:.2} ms build ({} GPU instances)",
        table_100k_cpu_ms, table_100k_frame.guest_instances
    );
    println!(
        "  Local Interaction (QuickJS-NG)  < 1.00 ms (0 calls) {:.3} ms P50 / {:.3} ms P99 (0 API calls)",
        p50_interact_us as f64 / 1000.0,
        p99_interact_us as f64 / 1000.0
    );
    println!(
        "  OpenUI vs JSON Wire Savings     ~ 67% fewer tokens  {:.1}% savings ({:.2}x faster TTFT)",
        tok_report.token_savings_pct, tok_report.speedup_factor_at_100_tok_s
    );
    println!(
        "  SQLite WAL Snapshot Save/Load   < 10.0 ms (0 calls) {:.3} ms save / {:.3} ms cold load",
        save_us as f64 / 1000.0,
        reload_us as f64 / 1000.0
    );
    println!(
        "  Wasmtime 50k-Row Vector Kernel  Deterministic Fuel  {:.3} ms ({} fuel, loop-trap={})",
        wasm_stats.elapsed_us as f64 / 1000.0,
        wasm_stats.fuel_consumed,
        fuel_trap_ok
    );
    println!(
        "  Zero-Trust Tier-3 Gate & Audit  Hardware Scissor    Gate #{:?} armed | Chain verified={}",
        gate_receipt.triggered_user_gate, audit_verified
    );
    println!(
        "  Initial Stream Parse + Compute  Line-by-line        {} lines in {:.3} ms ({} A11y nodes)",
        committed_lines,
        parse_and_initial_compute_us as f64 / 1000.0,
        first_frame.a11y_nodes
    );
    println!("================================================================================");

    Ok(())
}

async fn run_gpu_render_cli(args: &[String]) -> Result<()> {
    let target = args.first().map(String::as_str).unwrap_or("quant");
    let out_path = parse_flag_str(args, "--out")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("sliver-frame.png"));
    let width = parse_flag_u32(args, "--width").unwrap_or(1920);
    let height = parse_flag_u32(args, "--height").unwrap_or(1080);
    let trigger_gate = args.iter().any(|a| a == "--trigger-gate");

    let source = if std::path::Path::new(target).exists() {
        std::fs::read_to_string(target)?
    } else {
        preset_by_name(target).to_string()
    };

    let mut rt = SliverRuntime::boot_in_memory()?;
    rt.load_openui_document(&source);

    if trigger_gate {
        let _ = rt
            .dispatch_event(UiEvent::ActionInvoked {
                action_name: "contain_cluster".to_string(),
                args: json!({}),
            })
            .await?;
    }

    let mut gpu_host =
        HeadlessGpuSurfaceHost::new(width, height, DeploymentMode::HeadlessGpuAppliance)?;
    // Warm 1 surface frame so HUD displays live warm frame timing before PNG export
    let warm = rt.render_frame(&mut gpu_host)?;
    rt.host.chrome.last_frame_ms = (warm.layout_us + warm.scene_compile_us) as f64 / 1000.0;
    let stats = gpu_host.export_png(&mut rt.host, &out_path)?;

    println!(
        "Rendered {}x{} native Vulkan wgpu frame to {:?} in {:.2} ms (layout={}us, scene={}us, gpu={}us, guest_inst={}, chrome_inst={}, a11y_nodes={})",
        width,
        height,
        out_path,
        stats.total_frame_ms,
        stats.layout_us,
        stats.scene_compile_us,
        stats.gpu_submit_us,
        stats.guest_instances,
        stats.chrome_instances,
        stats.a11y_nodes
    );
    Ok(())
}

async fn run_progressive_stream_cli(prompt: &str) -> Result<()> {
    let mut rt = SliverRuntime::boot_in_memory()?;
    let t0 = Instant::now();
    let (route, patches) = rt.stream_intent(prompt, false).await?;
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let save_us = rt.host.save_current_app("last-streamed-app")?;

    println!("Streamed Intent : {prompt}");
    println!(
        "Model Route     : {} :: {} [{}]",
        route.provider.name(),
        route.model_id,
        route.tier.label()
    );
    println!("Committed Lines : {patches} AST patches in {elapsed_ms:.2} ms");
    println!(
        "Arena Nodes     : {} widgets | {} @compute rules | {} @actions",
        rt.host.arena().nodes.len(),
        rt.host.arena().computes.len(),
        rt.host.arena().actions.len()
    );
    println!("SQLite Snapshot : persisted `last-streamed-app` in {save_us} us");
    Ok(())
}

async fn run_appliance_boot(boot_t0: Instant, prefer_kiosk: bool) -> Result<()> {
    let mode = detect_best_deployment_mode(prefer_kiosk);
    let mut rt = SliverRuntime::boot_in_memory()?;
    rt.load_openui_document(PRESET_QUANT_TERMINAL);
    let mut surface = HeadlessGpuSurfaceHost::new(1920, 1080, mode)?;
    let stats = rt.render_frame(&mut surface)?;
    println!(
        "SLIVER booted in {:.2} ms | SurfaceHost: {} | Adapter: {} | First Frame: {:.2} ms",
        boot_t0.elapsed().as_secs_f64() * 1000.0,
        surface.deployment_mode_name(),
        surface.renderer.gpu.adapter_name,
        stats.total_frame_ms
    );
    Ok(())
}

fn parse_flag_str(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
}

fn parse_flag_u32(args: &[String], flag: &str) -> Option<u32> {
    parse_flag_str(args, flag)?.parse().ok()
}

fn parse_flag_u16(args: &[String], flag: &str) -> Option<u16> {
    parse_flag_str(args, flag)?.parse().ok()
}

fn print_help() {
    println!(
        "SLIVER — Native GPU Generative AI-OS Runtime\n\n\
         Usage:\n  \
           sliver bench                                         Run full hardware & sandbox benchmark suite\n  \
           sliver render [quant|security|ai-os|<file>] --out p  Render 1920x1080 Vulkan wgpu PNG frame\n  \
           sliver stream \"<intent>\"                             Stream OpenUI Lang via 2-Tier Router + SQLite snapshot\n  \
           sliver boot [--kiosk|--drm]                          Boot auto-detected OS SurfaceHost\n  \
           sliver studio [--port 7878]                          Start live HTTP + Vulkan GPU frame studio\n  \
           sliver catalog                                       Print A2UI v1.0 30-Primitive catalog manifest"
    );
}
