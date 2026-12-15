use anyhow::Result;
use serde_json::json;
use sliver_ai_bridge::read_live_linux_host_telemetry;
use sliver_host_core::UiEvent;
use sliver_os_shell::{
    DeploymentMode, HeadlessGpuSurfaceHost, PRESET_QUANT_TERMINAL, PRESET_SECURITY_TRIAGE,
    SliverRuntime, detect_best_deployment_mode, platform::DesktopKioskWindowApp, preset_by_name,
    studio::serve_live_studio,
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
            let mut rest: Vec<String> = args[2..].to_vec();
            let from = rest.iter().position(|a| a == "--from").map(|i| {
                rest.remove(i);
                (i < rest.len()).then(|| rest.remove(i))
            });
            let Some(from) = from.map_or(Ok(None), |f| f.map(Some).ok_or_else(|| anyhow::anyhow!("--from needs a file"))).ok() else {
                anyhow::bail!("--from needs a .openui file");
            };
            let prompt = if rest.is_empty() { "synthesize quant orderbook analytics workspace".to_string() } else { rest.join(" ") };
            run_progressive_stream_cli(&prompt, from.as_deref()).await?;
        }
        "chain" => run_chain_cli(&args[2..]).await?,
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
        "gui" => {
            let result = run_desktop_window_cli(&args[2..]).await;
            if let Err(e) = &result {
                eprintln!("Error: {e:?}");
            }
            sliver_os_shell::logfile::finish();
            if result.is_err() {
                std::process::exit(1);
            }
        }
        "fold" => {
            // The workspace as the model and the saved file see it: one statement per name.
            let Some(path) = args.get(2) else {
                anyhow::bail!("usage: sliver fold <file.openui>");
            };
            let mut parser = sliver_ui_dsl::StreamingParser::new();
            parser.parse_document(&std::fs::read_to_string(path)?);
            print!("{}", parser.arena.canonical_source());
        }
        "play" => {
            let Some(path) = args.get(2) else {
                anyhow::bail!("usage: sliver play <file.openui> [--out shot.png]");
            };
            let source = std::fs::read_to_string(path)?;
            let (report, mut rt) = sliver_os_shell::playtest::playtest(&source)?;
            for f in &report.facts {
                println!("fact: {f}");
            }
            for f in &report.failures {
                println!("failure: {f}");
            }
            for p in rt.workspace_problems() {
                println!("problem: {p}");
            }
            if let Some(out) = parse_flag_str(&args, "--out") {
                rt.host.chrome.shader_time = 3.0;
                let mut gpu_host = HeadlessGpuSurfaceHost::new(1440, 900, DeploymentMode::HeadlessGpuAppliance)?;
                for p in rt.shader_probe_problems(&mut gpu_host.renderer, 1440, 900) {
                    println!("pixels: {p}");
                }
                gpu_host.export_png(&mut rt.host, std::path::Path::new(&out))?;
            }
        }
        "check" => {
            let Some(path) = args.get(2) else {
                anyhow::bail!("usage: sliver check <file.openui> [--live --fill key=value --out shot.png]");
            };
            let report = if args.iter().any(|a| a == "--live") {
                check_workspace_live(path, &args[3..]).await?
            } else {
                check_workspace_file(path).await?
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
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
        "  System Typography : {} (2048x2048 R8Unorm GPU Glyph Atlas)",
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

fn probe_pixels(rt: &mut SliverRuntime, gpu: &mut Option<HeadlessGpuSurfaceHost>) -> Option<Vec<String>> {
    if !rt.has_shader() {
        return Some(Vec::new());
    }
    if gpu.is_none() {
        *gpu = HeadlessGpuSurfaceHost::new(1440, 900, DeploymentMode::HeadlessGpuAppliance).ok();
    }
    let g = gpu.as_mut()?;
    rt.shader_probe(&mut g.renderer, 1440, 900)
}

/// Rounds after a prompt's answer, as in the window. Returns the rounds sent.
/// The rounds of `prompt`, and the first answer it streams: a deep request starts with a fast draft.
fn plan_request(rt: &SliverRuntime, prompt: &str) -> sliver_os_shell::build::BuildLoop {
    let has_existing = rt.host.arena().root.is_some();
    let deep = rt.ai.auto_tier(&rt.host, prompt, has_existing) == sliver_ai_bridge::ModelTier::Deep;
    sliver_os_shell::build::BuildLoop::new(prompt, deep)
}

async fn build_rounds(rt: &mut SliverRuntime, mut lp: sliver_os_shell::build::BuildLoop, gpu: &mut Option<HeadlessGpuSurfaceHost>) -> u32 {
    use sliver_os_shell::build::{Step, report};
    // SLIVER_ROUNDS_DIR: the source and the report of each round, for evaluations
    let dump = std::env::var_os("SLIVER_ROUNDS_DIR").map(std::path::PathBuf::from);
    loop {
        let done_said = std::mem::take(&mut rt.host.parser.arena.done_said);
        let pixels = probe_pixels(rt, gpu);
        let rep = report(rt, (1440, 900), pixels, |played| probe_pixels(played, gpu));
        let source = rt.host.arena().canonical_source();
        let goals = rt.host.arena().meta.goals.clone();
        if let Some(d) = &dump {
            let _ = std::fs::create_dir_all(d);
            let _ = std::fs::write(d.join(format!("round{}.openui", lp.round)), &source);
            let lines: Vec<String> = rep.play.facts.iter().map(|f| format!("fact: {f}"))
                .chain(rep.play.failures.iter().map(|f| format!("failure: {f}")))
                .chain(rep.problems.iter().map(|p| format!("problem: {p}")))
                .chain([format!("goals: {}", goals.len()), format!("done said: {done_said}")])
                .collect();
            let _ = std::fs::write(d.join(format!("round{}.report.txt", lp.round)), lines.join("\n"));
        }
        match lp.after(&source, &goals, &rep, done_said) {
            Step::Round(p) => {
                eprintln!("SLIVER build: {} with the {:?} tier", lp.label(), lp.next_tier);
                if rt.image_allowed() && !rep.problems.iter().any(|p| p.contains("does not compile")) {
                    if let Some(g) = gpu.as_mut() {
                        rt.next_image = rt.snapshot_png(&mut g.renderer, 1440, 900);
                    }
                }
                if rt.stream_intent(&p, lp.next_tier).await.is_err() {
                    if let Some(src) = lp.best_source().map(str::to_string) {
                        rt.host.state = sliver_host_core::ReactiveStateStore::new();
                        rt.load_openui_document(&src);
                    }
                    return lp.round;
                }
            }
            Step::Finish { revert } => {
                if let Some(src) = revert {
                    rt.host.state = sliver_host_core::ReactiveStateStore::new();
                    rt.load_openui_document(&src);
                }
                return lp.round;
            }
        }
    }
}

fn problems_with_pixels(rt: &mut SliverRuntime, gpu: &mut Option<HeadlessGpuSurfaceHost>) -> Vec<String> {
    let mut problems = rt.workspace_problems();
    if rt.has_shader() {
        if gpu.is_none() {
            *gpu = HeadlessGpuSurfaceHost::new(1440, 900, DeploymentMode::HeadlessGpuAppliance).ok();
        }
        if let Some(g) = gpu.as_mut() {
            rt.host.chrome.shader_time = 2.0;
            problems.extend(rt.shader_probe_problems(&mut g.renderer, 1440, 900));
        }
    }
    problems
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

    // A saved session: its version on screen, with the history column open.
    if let Some(path) = parse_flag_str(args, "--history") {
        let h: sliver_os_shell::history::History = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        if let Some(v) = h.current().or_else(|| h.latest()) {
            rt.host.state = sliver_host_core::ReactiveStateStore::new();
            rt.load_openui_document(&v.state);
            rt.host.chrome.workspace_title = v.title.clone();
            rt.host.chrome.target_label = format!("Edit · {} · v{}", v.title, v.n);
        }
        let panel = &mut rt.host.chrome.history;
        panel.visible = true;
        panel.cards = h.cards();
        panel.viewing_old = h.viewing_old();
        panel.first = sliver_renderer::history_first_for_latest(panel, width as f32, height as f32);
    }

    if let Some(px) = parse_flag_u32(args, "--scroll") {
        rt.host.chrome.scroll_y = px as f32;
    }
    // `--pointer x,y[,down]`: the pointer over the window, to see the hover and press looks.
    if let Some(p) = parse_flag_str(args, "--pointer") {
        let parts: Vec<&str> = p.split(',').collect();
        if let (Some(x), Some(y)) = (parts.first().and_then(|v| v.parse().ok()), parts.get(1).and_then(|v| v.parse().ok())) {
            rt.host.chrome.pointer = Some((x, y));
            if parts.get(2) == Some(&"down") {
                rt.host.chrome.pointer_down = Some((x, y));
            }
        }
    }
    // Shaders are drawn at a fixed time, so two renders of a workspace match.
    rt.host.chrome.shader_time = parse_flag_str(args, "--time").and_then(|t| t.parse().ok()).unwrap_or(2.0);

    if args.iter().any(|a| a == "--sources") {
        // One pass of the source manager without network: the setup panel and the waiting states.
        let mut manager = sliver_os_shell::sources::SourceManager::default();
        manager.tick(&mut rt, Instant::now());
        if let Some(first) = rt.host.chrome.setup.fields.first_mut() {
            first.value = "Paris".to_string();
        }
        rt.host.chrome.setup.focused = Some(0);
    }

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

async fn run_progressive_stream_cli(prompt: &str, from: Option<&str>) -> Result<()> {
    let mut rt = SliverRuntime::boot_in_memory()?;
    // an edit of a saved workspace, as Enter does in the window
    if let Some(path) = from {
        rt.load_openui_document(&std::fs::read_to_string(path)?);
    }
    let t0 = Instant::now();
    let lp = plan_request(&rt, prompt);
    let (route, patches) = rt.stream_intent(&lp.first_prompt(), lp.first_tier()).await?;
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
    // Rounds: the model gets what the host found and saw (names and errors, no values).
    let mut gpu: Option<HeadlessGpuSurfaceHost> = None;
    if patches > 0 {
        println!("Problems found  : {}", problems_with_pixels(&mut rt, &mut gpu).len());
        let t1 = Instant::now();
        let rounds = build_rounds(&mut rt, lp, &mut gpu).await;
        let left = problems_with_pixels(&mut rt, &mut gpu);
        println!(
            "Build rounds    : {rounds} in {:.0} ms, {} problem(s) left",
            t1.elapsed().as_secs_f64() * 1000.0,
            left.len()
        );
        for p in &left {
            println!("  - {p}");
        }
    }
    if patches > 0 {
        let path = rt.save_workspace()?;
        println!("Saved Workspace : {} (open it with `sliver gui <file>`)", path.display());
    }
    Ok(())
}

/// `sliver chain [--out DIR] "first prompt" "edit 1" "edit 2" ...`: the first prompt creates a
/// workspace, each next one edits it (Enter in the window), with one repair round per turn.
/// Writes `DIR/v<N>.openui` (the folded state after each turn) and prints one JSON report.
async fn run_chain_cli(args: &[String]) -> Result<()> {
    let mut out_dir: Option<std::path::PathBuf> = None;
    let mut prompts = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--out" {
            out_dir = args.get(i + 1).map(std::path::PathBuf::from);
            i += 2;
            continue;
        }
        prompts.push(args[i].clone());
        i += 1;
    }
    if prompts.is_empty() {
        anyhow::bail!("usage: sliver chain [--out DIR] \"first prompt\" \"edit\" ...");
    }
    if let Some(d) = &out_dir {
        std::fs::create_dir_all(d)?;
    }
    let mut rt = SliverRuntime::boot_in_memory()?;
    let mut turns = Vec::new();
    // The same versions as the window keeps: `sliver render --history DIR/history.json` shows them.
    let mut history = sliver_os_shell::history::History::new();
    let mut gpu: Option<HeadlessGpuSurfaceHost> = None;
    for (n, prompt) in prompts.iter().enumerate() {
        let t0 = Instant::now();
        let lp = plan_request(&rt, prompt);
        let result = rt.stream_intent(&lp.first_prompt(), lp.first_tier()).await;
        let (model, lines, error) = match &result {
            Ok((route, count)) => (route.model_id.clone(), *count, None),
            Err(e) => (String::new(), 0, Some(format!("{e:#}"))),
        };
        let rounds = if error.is_none() { build_rounds(&mut rt, lp, &mut gpu).await } else { 0 };
        let repaired = rounds > 0;
        let state = rt.host.arena().canonical_source();
        if let Some(d) = &out_dir {
            std::fs::write(d.join(format!("v{}.openui", n + 1)), &state)?;
        }
        if error.is_none() {
            use sliver_os_shell::history::TurnMode;
            let (mode, parent) = if n == 0 { (TurnMode::New, None) } else { (TurnMode::Edit, history.current().map(|v| v.n)) };
            let title = rt.host.chrome.workspace_title.clone();
            let secs = t0.elapsed().as_secs_f64();
            history.push(mode, prompt, parent, state.clone(), &title, &model, secs, rounds);
        }
        turns.push(serde_json::json!({
            "prompt": prompt,
            "model": model,
            "lines": lines,
            "error": error,
            "ms": t0.elapsed().as_millis() as u64,
            "repaired": repaired,
            "rounds": rounds,
            "title": rt.host.arena().meta.title,
            "statements": state.lines().filter(|l| !l.trim().is_empty()).count(),
            "problems": problems_with_pixels(&mut rt, &mut gpu),
        }));
        if error.is_some() {
            break;
        }
    }
    if let Some(d) = &out_dir {
        history.id = "chain".to_string();
        std::fs::write(d.join("history.json"), serde_json::to_string_pretty(&history)?)?;
    }
    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "turns": turns }))?);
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

/// Opens the native `winit` + `wgpu` window on a preset, an `.openui` file, or an AI-streamed intent.
/// `DesktopKioskWindowApp::run` blocks: winit needs the main thread, which runs this `main` future.
async fn run_desktop_window_cli(args: &[String]) -> Result<()> {
    if let Some(path) = sliver_os_shell::logfile::tee_output() {
        println!("SLIVER desktop: log in {}", path.display());
    }
    let kiosk = args.iter().any(|a| a == "--kiosk");
    let prompt = parse_flag_str(args, "--prompt");
    let target = args.first().filter(|a| !a.starts_with("--"));

    // Without a preset or a file, the window opens on an empty workspace with the AI bar focused.
    // A `.json` file is a saved history (`~/.sliver/history/`): the session goes on.
    let mut rt = SliverRuntime::boot_in_memory()?;
    let mut history = None;
    if let Some(target) = target {
        let path = std::path::Path::new(target);
        if path.extension().is_some_and(|e| e == "json") {
            let text = std::fs::read_to_string(path)?;
            history = Some(serde_json::from_str::<sliver_os_shell::history::History>(&text)?);
        } else {
            let source = if path.exists() {
                std::fs::read_to_string(target)?
            } else {
                preset_by_name(target).to_string()
            };
            rt.load_openui_document(&source);
        }
    }

    DesktopKioskWindowApp::new(rt, kiosk)
        .with_history(history)
        .with_initial_prompt(prompt)
        .run()
}

/// Loads a workspace file and reports, as JSON, what it holds and what is wrong with it. Used by
/// `scripts/eval-prompts.py` to score generations.
async fn check_workspace_file(path: &str) -> Result<serde_json::Value> {
    let source = std::fs::read_to_string(path)?;
    let mut rt = SliverRuntime::boot_in_memory()?;
    rt.load_openui_document(&source);
    // The report describes the workspace as loaded; the probe then changes the state.
    let report = workspace_report(&rt);
    let probe = probe_interactions(&mut rt).await;
    Ok(with_probe(report, probe, rt.workspace_problems()))
}

/// Adds the probe's errors, and the problems the interactions caused, to the report's problems.
fn with_probe(mut report: serde_json::Value, probe: serde_json::Value, after: Vec<String>) -> serde_json::Value {
    if let Some(list) = report["problems"].as_array_mut() {
        let found = probe["problems"].as_array().cloned().unwrap_or_default();
        for p in found.into_iter().chain(after.into_iter().map(serde_json::Value::String)) {
            if !list.contains(&p) {
                list.push(p);
            }
        }
    }
    report["interaction"] = probe;
    report
}

/// Plays what a user would try first: one run of each `@every` timer, a drag, a wheel step and a
/// click on each canvas with handlers, and one click on each button. Errors become problems; the
/// compute errors they cause show in the report's problems too.
async fn probe_interactions(rt: &mut SliverRuntime) -> serde_json::Value {
    use sliver_renderer::{DirtyLayoutEngine, canvas_handler};
    use sliver_ui_dsl::WidgetKind;
    let mut problems = Vec::new();
    let mut tried = Vec::new();

    let timers: Vec<(String, u64)> = rt.host.arena().timers.iter().map(|(k, v)| (k.clone(), *v)).collect();
    for (name, ms) in timers {
        tried.push(format!("@every {ms}"));
        if let Err(e) = rt.run_transient_action(&name, &json!({})) {
            problems.push(format!("`@every {ms}` fails: {}", sliver_os_shell::scrub_error(&format!("{e:#}"))));
        }
    }

    let canvases: Vec<_> = rt
        .host
        .arena()
        .nodes
        .iter()
        .filter(|(_, n)| n.kind == WidgetKind::Canvas2D)
        .map(|(id, n)| {
            let handlers: Vec<(&str, String)> = ["drag", "wheel", "click"]
                .into_iter()
                .filter_map(|k| canvas_handler(n, k).map(|a| (k, a)))
                .collect();
            (id, handlers)
        })
        .collect();
    let commands = |rt: &SliverRuntime, id| {
        rt.host
            .arena()
            .nodes
            .get(id)
            .and_then(|n| n.args.first().map(|p| rt.host.state.resolve_prop(p)))
            .unwrap_or_default()
    };
    let mut drag_changes = Vec::new();
    for (id, handlers) in canvases {
        for (kind, action) in handlers {
            let args = match kind {
                "drag" => json!({ "x": 10.0, "y": 10.0, "dx": 40.0, "dy": 25.0 }),
                "wheel" => json!({ "x": 0.0, "y": 0.0, "delta": 1.0 }),
                _ => json!({ "x": 0.0, "y": 0.0 }),
            };
            tried.push(format!("canvas on_{kind}"));
            let before = commands(rt, id);
            match rt.run_transient_action(&action, &args) {
                Ok(_) if kind == "drag" => drag_changes.push(before != commands(rt, id)),
                Ok(_) => {}
                Err(e) => problems.push(format!(
                    "canvas `on_{kind}: {action}` fails: {}",
                    sliver_os_shell::scrub_error(&format!("{e:#}"))
                )),
            }
        }
    }

    let mut layout = DirtyLayoutEngine::new();
    layout.resolve_layout(rt.host.arena(), &rt.host.state, 1440, 900);
    let mut buttons: Vec<String> = layout
        .hit_regions
        .iter()
        .filter(|h| h.kind == WidgetKind::Button)
        .filter(|h| {
            !rt.host
                .arena()
                .nodes
                .get(h.node_id)
                .is_some_and(|n| sliver_renderer::interact::widget_disabled(n, &rt.host.state))
        })
        .filter_map(|h| h.action_name.clone())
        .collect();
    buttons.dedup();
    for action_name in buttons {
        tried.push(format!("button {action_name}"));
        if let Err(e) = rt
            .dispatch_event(UiEvent::ActionInvoked { action_name: action_name.clone(), args: json!({}) })
            .await
        {
            problems.push(format!(
                "button action `{action_name}` fails: {}",
                sliver_os_shell::scrub_error(&format!("{e:#}"))
            ));
        }
    }
    json!({ "tried": tried, "problems": problems, "canvas_drag_changes": drag_changes })
}

/// `sliver check <file> --live`: answers the setup panel with the `--fill key=value` values
/// (`--file name=path` for file sources), approves each host, reads the sources for real,
/// then reports the workspace with its data. `--out shot.png` also renders the result.
async fn check_workspace_live(path: &str, args: &[String]) -> Result<serde_json::Value> {
    use sliver_host_core::SetupFieldKind;
    use sliver_os_shell::sources::SourceManager;
    let source = std::fs::read_to_string(path)?;
    let mut rt = SliverRuntime::boot_in_memory()?;
    rt.load_openui_document(&source);

    let mut fills = std::collections::BTreeMap::new();
    let mut files = std::collections::BTreeMap::new();
    let mut out = None;
    // Answers for the fields not named with --fill / --file.
    let mut fill_default: Option<String> = None;
    let mut file_default: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--fill", Some(kv)) => {
                if let Some((k, v)) = kv.split_once('=') {
                    fills.insert(k.to_string(), v.to_string());
                }
                i += 1;
            }
            ("--file", Some(kv)) => {
                if let Some((k, v)) = kv.split_once('=') {
                    files.insert(k.to_string(), std::path::PathBuf::from(v));
                }
                i += 1;
            }
            ("--out", Some(p)) => {
                out = Some(p.clone());
                i += 1;
            }
            ("--fill-default", Some(v)) => {
                fill_default = Some(v.clone());
                i += 1;
            }
            ("--file-default", Some(v)) => {
                file_default = Some(v.clone());
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }

    let mut manager = SourceManager::default();
    for (name, path) in &files {
        manager.set_file(name, path.clone());
    }
    let mut asked = std::collections::BTreeMap::new();
    let mut typed = std::collections::BTreeSet::new();
    let mut unanswered = std::collections::BTreeSet::new();
    let mut reads = Vec::new();
    let mut repairs = Vec::new();
    // `--repair`: like the window, the model fixes a source the API refused, then the sources run again.
    let repair = args.iter().any(|a| a == "--repair");
    for round in 0..2 {
    let deadline = Instant::now() + std::time::Duration::from_secs(40);
    while Instant::now() < deadline {
        let (starts, next) = manager.tick(&mut rt, Instant::now());

        // Answer the setup panel as the user would.
        let fields = std::mem::take(&mut rt.host.chrome.setup.fields);
        let mut values = serde_json::Map::new();
        let mut kept = Vec::new();
        let filled_before = fields.len();
        for field in fields {
            asked.insert(field.key.clone(), format!("{:?}", field.kind));
            let value = fills.get(&field.key).cloned().or_else(|| match field.kind {
                SetupFieldKind::File => files
                    .get(&field.key)
                    .map(|p| p.display().to_string())
                    .or_else(|| file_default.clone()),
                SetupFieldKind::Text => fill_default.clone(),
                SetupFieldKind::Secret => None,
            });
            match (field.kind, value) {
                (SetupFieldKind::Text, Some(v)) => {
                    values.insert(field.key.clone(), serde_json::Value::String(v));
                }
                (SetupFieldKind::Secret, Some(v)) => {
                    let host = manager.secret_host(&field.key).unwrap_or("").to_string();
                    rt.host.source_secrets.set(&field.key, &host, v);
                }
                (SetupFieldKind::File, Some(v)) => manager.set_file(&field.key, v.into()),
                (_, None) => {
                    unanswered.insert(field.key.clone());
                    kept.push(field);
                }
            }
        }
        let mut answered = kept.len() < filled_before;
        rt.host.chrome.setup.fields = kept;
        // A source may wait for a key the interface edits itself (`Input(binding: $city)`): the
        // user types the default value there.
        if let Some(v) = &fill_default {
            let defs: Vec<_> = rt.host.arena().sources.values().cloned().collect();
            for def in defs {
                let plan = sliver_ai_bridge::sources::plan_source(&def, rt.host.state.as_map(), &rt.host.source_secrets, None);
                if let sliver_ai_bridge::sources::SourcePlan::NeedsValues(keys) = plan {
                    for key in keys {
                        let computed = rt.host.arena().compute_by_target.contains_key(&key);
                        let empty = rt.host.state.get(&key).is_none_or(|x| x.is_null() || x.as_str() == Some(""));
                        if !computed && empty && !values.contains_key(&key) {
                            typed.insert(key.clone());
                            values.insert(key, serde_json::Value::String(v.clone()));
                            answered = true;
                        }
                    }
                }
            }
        }
        rt.set_host_values(values);

        let mut approved = false;
        if let Some(modal) = rt.host.chrome.pending_modal.as_ref() {
            let request_id = modal.request_id;
            let _ = rt
                .dispatch_event(UiEvent::CapabilityGateDecision { request_id, approved: true })
                .await;
            approved = manager.on_gate_decision(request_id, true);
        }

        let started = !starts.is_empty();
        for (name, fingerprint, read) in starts {
            let t0 = Instant::now();
            let result = sliver_ai_bridge::sources::read_source(read).await;
            reads.push(serde_json::json!({
                "source": name,
                "ok": result.is_ok(),
                "ms": t0.elapsed().as_millis() as u64,
                "error": result.as_ref().err().map(|e| rt.host.source_secrets.redact(e.clone())),
            }));
            manager.on_result(&mut rt, &name, &fingerprint, result);
        }
        if started || answered || approved {
            continue;
        }
        // Wait for inputs to settle; stop at the first periodic refresh.
        match next {
            Some(due) if due.saturating_duration_since(Instant::now()) < std::time::Duration::from_secs(3) => {
                tokio::time::sleep(due.saturating_duration_since(Instant::now())).await;
            }
            _ => break,
        }
    }
        // A refused request first; else, the parts that fail once the data is there.
        let mut problems = rt.source_problems();
        if problems.is_empty() && rt.sources_settled() {
            problems = rt.data_problems();
        }
        if round > 0 || !repair || problems.is_empty() {
            break;
        }
        let t0 = Instant::now();
        let result = rt.stream_intent(&sliver_os_shell::repair_prompt(&problems), sliver_ai_bridge::TierChoice::Auto).await;
        repairs.push(serde_json::json!({
            "problems": problems,
            "ok": result.is_ok(),
            "ms": t0.elapsed().as_millis() as u64,
        }));
        if result.is_err() {
            break;
        }
        manager.reset_runs();
    }

    let mut report = workspace_report(&rt);
    let statuses: serde_json::Map<String, serde_json::Value> = rt
        .host
        .arena()
        .sources
        .keys()
        .map(|name| {
            let get = |suffix: &str| rt.host.state.get(&format!("{name}{suffix}")).cloned().unwrap_or_default();
            (name.clone(), serde_json::json!({ "status": get("_status"), "error": get("_error") }))
        })
        .collect();
    report["live"] = serde_json::json!({
        "asked": asked,
        "typed": typed,
        "unanswered": unanswered,
        "reads": reads,
        "repairs": repairs,
        "sources": statuses,
    });
    if !repairs.is_empty() {
        // Keep the fixed workspace next to the checked one.
        let fixed = format!("{}.fixed.openui", path.trim_end_matches(".openui"));
        std::fs::write(&fixed, &rt.host.dsl_transcript)?;
        report["live"]["fixed_file"] = serde_json::Value::String(fixed);
    }
    rt.host.chrome.shader_time = 2.0;
    let mut pixels = Vec::new();
    if out.is_some() || rt.has_shader() {
        let mut gpu_host = HeadlessGpuSurfaceHost::new(1440, 900, DeploymentMode::HeadlessGpuAppliance)?;
        let _ = rt.render_frame(&mut gpu_host)?;
        pixels = rt.shader_probe_problems(&mut gpu_host.renderer, 1440, 900);
        if let Some(out) = out {
            gpu_host.export_png(&mut rt.host, std::path::Path::new(&out))?;
        }
    }
    // Interactions with the data loaded: their errors count too.
    let probe = probe_interactions(&mut rt).await;
    let mut after = rt.workspace_problems();
    after.extend(pixels);
    // A source that never starts although its data arrived is a failure the user would see.
    after.extend(rt.stuck_sources().into_iter().map(|(source, key)| {
        format!("`@source {source}` never starts: `${key}` stays empty although its data has loaded")
    }));
    Ok(with_probe(report, probe, after))
}

fn workspace_report(rt: &SliverRuntime) -> serde_json::Value {
    use sliver_ui_dsl::{PropValue, WidgetKind};
    let arena = rt.host.arena();
    let mut kinds = serde_json::Map::new();
    let mut canvas_handlers = Vec::new();
    for node in arena.nodes.values() {
        let entry = kinds.entry(node.kind.as_str().to_string()).or_insert(0.into());
        *entry = (entry.as_u64().unwrap_or(0) + 1).into();
        if node.kind == WidgetKind::Canvas2D {
            for (k, v) in &node.named_props {
                if matches!(v, PropValue::ActionRef(_)) {
                    canvas_handlers.push(k.clone());
                }
            }
        }
    }
    let largest_array = rt
        .host
        .state
        .as_map()
        .iter()
        .filter_map(|(k, v)| v.as_array().map(|a| (k.clone(), a.len())))
        .max_by_key(|(_, n)| *n);
    // SLIVER_SCREEN=WxH: the size of the workspace area to describe (1440x900 by default)
    let (w, h) = std::env::var("SLIVER_SCREEN")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
        .unwrap_or((1440, 900));
    let t0 = std::time::Instant::now();
    let screen = rt.screen_digest(w, h);
    let screen_us = t0.elapsed().as_micros() as u64;
    serde_json::json!({
        "screen_us": screen_us,
        "title": arena.meta.title,
        "root": arena.root.is_some(),
        "screen": screen.lines,
        "screen_problems": screen.layout.iter().chain(&screen.data).collect::<Vec<_>>(),
        "widgets": arena.nodes.len(),
        "kinds": kinds,
        "computes": arena.computes.len(),
        "actions": arena.action_by_name.keys().filter(|k| !k.starts_with("__")).collect::<Vec<_>>(),
        "timers": arena.timers,
        "sources": arena.sources.values().map(|s| serde_json::json!({
            "name": s.name, "url": s.url, "file": s.file, "system": s.system, "headers": s.headers.keys().collect::<Vec<_>>(),
            // `url: $full_url` resolved against the state, as the host would read it.
            "resolved_url": s.url.strip_prefix('$')
                .map(|k| rt.host.state.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string())
                .unwrap_or_else(|| s.url.clone()),
            "secret_in_header": s.headers.values().any(|v| v.contains("{secret:")),
        })).collect::<Vec<_>>(),
        "inputs": arena.inputs.values().map(|i| serde_json::json!({
            "name": i.name, "secret": i.secret, "host": i.host,
        })).collect::<Vec<_>>(),
        "canvas_handlers": canvas_handlers,
        "shaders": arena.nodes.values().filter(|n| n.kind == WidgetKind::Shader).map(|n| {
            let name = sliver_renderer::shader::shader_name(n, &rt.host.state);
            let iface = sliver_renderer::shader::interface_of(n);
            let code = arena.shaders.get(&name).map(|d| d.code.as_str()).unwrap_or("");
            let mouse = ["iMouse", "iDrag", "iZoom", "slOrbitCamera"].iter().any(|k| code.contains(k));
            serde_json::json!({
                "name": name,
                "inputs": iface.values,
                "series": iface.series,
                "mouse": mouse,
                "lines": code.lines().count(),
            })
        }).collect::<Vec<_>>(),
        "largest_state_array": largest_array,
        "problems": rt.workspace_problems(),
        "ignored_lines": rt.ignored_lines(),
    })
}

fn print_help() {
    println!(
        "SLIVER — Native GPU Generative AI-OS Runtime\n\n\
         Usage:\n  \
           sliver bench                                         Run full hardware & sandbox benchmark suite\n  \
           sliver render [quant|security|ai-os|<file>] --out p  Render 1920x1080 Vulkan wgpu PNG frame\n  \
           sliver stream [--from FILE] \"<intent>\"               Stream OpenUI Lang via 2-Tier Router (--from: edit that workspace)\n  \
           sliver boot [--kiosk|--drm]                          Boot auto-detected OS SurfaceHost\n  \
           sliver studio [--port 7878]                          Start live HTTP + Vulkan GPU frame studio\n  \
           sliver gui [quant|security|ai-os|<file>] [--kiosk]   Open the native desktop window (empty without argument)\n  \
           sliver gui --prompt \"<intent>\"                       Open the window and stream an intent into it\n  \
           sliver gui ~/.sliver/history/<session>.json          Reopen a saved session with its versions\n  \
           sliver render --history <session.json> --out p.png   Render a session's version with its history column\n  \
           sliver render <file> --pointer x,y[,down] --out p    Render with the pointer there (hover, press looks)\n  \
           sliver chain [--out DIR] \"<intent>\" \"<edit>\" ...     Run a multi-turn session; DIR gets vN.openui + history.json\n  \
           sliver fold <file.openui>                            Print the workspace with one statement per name\n  \
           sliver check <file.openui>                           Report a workspace's content and problems as JSON\n  \
           sliver check <file> --live --fill k=v [--out p.png]  Same, after reading its data sources for real\n  \
           sliver catalog                                       Print A2UI v1.0 30-Primitive catalog manifest\n\n\
         Window keys: Enter changes the workspace on screen, Cmd+Enter starts a new one,\n\
         Cmd+Y shows the history, Cmd+[ / Cmd+] (or Cmd+Option+Left/Right) step through versions."
    );
}
