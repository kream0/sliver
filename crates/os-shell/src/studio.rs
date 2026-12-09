use crate::{HeadlessGpuSurfaceHost, SliverRuntime, platform::DeploymentMode};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sliver_ai_bridge::read_live_linux_host_telemetry;
use sliver_host_core::UiEvent;
use sliver_ui_dsl::A2UiCatalogManifest;
use tokio::sync::{mpsc, oneshot};

enum StudioCmd {
    Status(oneshot::Sender<StudioStatusResp>),
    Event(UiEvent, oneshot::Sender<Result<Value, String>>),
    Load(LoadPresetReq, oneshot::Sender<Value>),
    RenderPng(oneshot::Sender<Result<Vec<u8>, String>>),
}

#[derive(Clone)]
pub struct StudioHandle {
    cmd_tx: mpsc::Sender<StudioCmd>,
}

#[derive(Debug, Deserialize)]
pub struct LoadPresetReq {
    pub preset: Option<String>,
    pub dsl: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct StudioStatusResp {
    pub catalog: A2UiCatalogManifest,
    pub gpu_adapter: String,
    pub gpu_backend: String,
    pub telemetry: Value,
    pub chrome: sliver_host_core::TrustedHostChromeState,
    pub state: Value,
    pub dsl: String,
}

/// Runs a live HTTP + dedicated-actor Vulkan GPU frame studio server (`sliver studio --port 7878`).
pub async fn serve_live_studio(mut runtime: SliverRuntime, port: u16) -> Result<()> {
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<StudioCmd>(32);
    let (ready_tx, ready_rx) = oneshot::channel::<Result<(), String>>();

    std::thread::Builder::new()
        .name("sliver-studio-actor".to_string())
        .spawn(move || {
            let Ok(local_rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                let _ = ready_tx.send(Err("Failed to build studio tokio runtime".into()));
                return;
            };

            let mut gpu_host = match HeadlessGpuSurfaceHost::new(
                1600,
                960,
                DeploymentMode::HeadlessGpuAppliance,
            ) {
                Ok(h) => {
                    let _ = ready_tx.send(Ok(()));
                    h
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e.to_string()));
                    return;
                }
            };

            local_rt.block_on(async move {
                while let Some(cmd) = cmd_rx.recv().await {
                    match cmd {
                        StudioCmd::Status(reply) => {
                            let _ = reply.send(StudioStatusResp {
                                catalog: A2UiCatalogManifest::current(),
                                gpu_adapter: gpu_host.renderer.gpu.adapter_name.clone(),
                                gpu_backend: gpu_host.renderer.gpu.backend_name.clone(),
                                telemetry: read_live_linux_host_telemetry(&runtime.host),
                                chrome: runtime.host.chrome.clone(),
                                state: runtime.host.state.to_json_value(),
                                dsl: runtime.host.dsl_transcript.clone(),
                            });
                        }
                        StudioCmd::Event(evt, reply) => {
                            let res = runtime
                                .dispatch_event(evt)
                                .await
                                .map(|receipt| {
                                    json!({
                                        "ok": true,
                                        "receipt": receipt,
                                        "state": runtime.host.state.to_json_value(),
                                        "chrome": runtime.host.chrome,
                                    })
                                })
                                .map_err(|e| e.to_string());
                            let _ = reply.send(res);
                        }
                        StudioCmd::Load(req, reply) => {
                            let src = if let Some(dsl) = req.dsl {
                                dsl
                            } else {
                                crate::preset_by_name(req.preset.as_deref().unwrap_or("quant"))
                                    .to_string()
                            };
                            let lines = runtime.load_openui_document(&src);
                            let _ = reply.send(json!({
                                "ok": true,
                                "committed_lines": lines,
                                "title": runtime.host.chrome.workspace_title,
                            }));
                        }
                        StudioCmd::RenderPng(reply) => {
                            let tmp = std::env::temp_dir()
                                .join(format!("sliver-studio-{}.png", std::process::id()));
                            let res = gpu_host
                                .export_png(&mut runtime.host, &tmp)
                                .and_then(|_| Ok(std::fs::read(&tmp)?))
                                .map_err(|e| e.to_string());
                            let _ = reply.send(res);
                        }
                    }
                }
            });
        })?;

    ready_rx
        .await
        .map_err(|e| anyhow::anyhow!(e))?
        .map_err(|e| anyhow::anyhow!(e))?;

    let handle = StudioHandle { cmd_tx };

    let app = Router::new()
        .route("/api/status", get(handle_status))
        .route("/api/event", post(handle_event))
        .route("/api/load", post(handle_load))
        .route("/api/frame.png", get(handle_frame_png))
        .with_state(handle);

    let addr = format!("0.0.0.0:{port}");
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!("SLIVER Live GPU Studio listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn handle_status(State(st): State<StudioHandle>) -> impl IntoResponse {
    let (tx, rx) = oneshot::channel();
    if st.cmd_tx.send(StudioCmd::Status(tx)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    match rx.await {
        Ok(resp) => Json(resp).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn handle_event(
    State(st): State<StudioHandle>,
    Json(evt): Json<UiEvent>,
) -> impl IntoResponse {
    let (tx, rx) = oneshot::channel();
    if st.cmd_tx.send(StudioCmd::Event(evt, tx)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    match rx.await {
        Ok(Ok(val)) => (StatusCode::OK, Json(val)).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn handle_load(
    State(st): State<StudioHandle>,
    Json(req): Json<LoadPresetReq>,
) -> impl IntoResponse {
    let (tx, rx) = oneshot::channel();
    if st.cmd_tx.send(StudioCmd::Load(req, tx)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    match rx.await {
        Ok(val) => Json(val).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn handle_frame_png(State(st): State<StudioHandle>) -> impl IntoResponse {
    let (tx, rx) = oneshot::channel();
    if st.cmd_tx.send(StudioCmd::RenderPng(tx)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    match rx.await {
        Ok(Ok(bytes)) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "image/png")],
            bytes,
        )
            .into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("GPU render error: {e}"),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Studio actor error: {e}"),
        )
            .into_response(),
    }
}
