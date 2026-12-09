use serde_json::json;
use sliver_ai_bridge::McpServerConfig;
use sliver_host_core::UiEvent;
use sliver_os_shell::{DeploymentMode, HeadlessGpuSurfaceHost, SliverRuntime};
use std::path::PathBuf;

#[tokio::test]
async fn full_five_stage_pipeline_with_vulkan_30_primitives_and_stdio_mcp() {
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();

    let mut rt = SliverRuntime::boot_in_memory().expect("boot runtime");

    // 1. Load complete 30-Primitive Native Catalog workspace
    let catalog_dsl =
        std::fs::read_to_string(workspace_root.join("workspaces/catalog_30_primitives.openui"))
            .expect("read catalog_30_primitives.openui");
    let lines = rt.load_openui_document(&catalog_dsl);
    assert!(lines >= 10);
    assert_eq!(rt.host.arena().unresolved_placeholder_count(), 0);

    // 2. Stage 1: Local <1ms slider interaction (0 cloud API calls)
    let receipt = rt
        .dispatch_event(UiEvent::SliderChanged {
            pointer: "$threshold".to_string(),
            value: 15.0,
        })
        .await
        .expect("slider dispatch");
    assert_eq!(receipt.cloud_api_calls, 0);
    assert_eq!(receipt.dirty_computes_evaluated, 1);

    // 3. Stage 4: Native Vulkan wgpu offscreen GPU render + AccessKit tree check
    let mut gpu_host =
        HeadlessGpuSurfaceHost::new(1280, 720, DeploymentMode::HeadlessGpuAppliance)
            .expect("init Vulkan wgpu host");
    let out_png = std::env::temp_dir().join("sliver_test_30_primitives.png");
    let frame = gpu_host
        .export_png(&mut rt.host, &out_png)
        .expect("render 30-primitive Vulkan PNG");
    assert!(frame.guest_instances > 40);
    assert!(frame.chrome_instances > 10);
    assert!(frame.a11y_nodes >= 25);
    assert!(std::fs::metadata(&out_png).unwrap().len() > 8_000);

    // 4. Stage 5: Real subprocess `stdio` MCP discovery & 3-tier Capability Gate
    let mcp_script = workspace_root.join("deploy/mcp-servers/sample_stdio_mcp.py");
    rt.ai.mcp.register_server(
        "repo_ops",
        McpServerConfig::Stdio {
            command: "python3".to_string(),
            args: vec![mcp_script.to_string_lossy().into_owned()],
        },
    );
    let discovered = rt
        .ai
        .mcp
        .discover_remote_tools("repo_ops", &rt.host.vault)
        .await
        .expect("discover stdio MCP tools");
    assert_eq!(discovered.len(), 2);

    // Read-only `get_workspace_git_summary` passes silently and binds straight into `$git_info`
    let read_out = rt
        .ai
        .mcp
        .call_tool_gated(
            &mut rt.host,
            "repo_ops",
            "get_workspace_git_summary",
            json!({}),
            Some("$git_info"),
        )
        .await
        .expect("call read-only stdio MCP tool");
    assert!(read_out.executed);
    assert_eq!(
        rt.host.state.get("$git_info").unwrap()["catalog_primitives"],
        json!(30)
    );

    // Mutating `publish_production_deployment` triggers Non-Spoofable Tier-3 Host Gate!
    let mut_out = rt
        .ai
        .mcp
        .call_tool_gated(
            &mut rt.host,
            "repo_ops",
            "publish_production_deployment",
            json!({ "environment": "production" }),
            None,
        )
        .await
        .expect("call mutating stdio MCP tool");
    assert!(!mut_out.executed);
    let gate_id = mut_out.pending_user_gate_id.expect("paused at Tier-3 gate");
    assert!(rt.host.chrome.pending_modal.is_some());

    // Deny from Trusted Host Chrome and verify cryptographic SHA-256 audit chain integrity
    rt.dispatch_event(UiEvent::CapabilityGateDecision {
        request_id: gate_id,
        approved: false,
    })
    .await
    .unwrap();
    assert!(rt.host.chrome.pending_modal.is_none());
    assert!(rt.host.broker.verify_audit_chain());
}
