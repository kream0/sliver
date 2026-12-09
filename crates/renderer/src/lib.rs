pub mod a11y;
pub mod gpu;
pub mod layout;
pub mod scene;
pub mod text;

pub use a11y::build_accesskit_tree_update;
pub use gpu::WgpuVectorRenderer;
pub use layout::{DirtyLayoutEngine, HitRegion, LayoutBox, TRUSTED_CHROME_HEIGHT};
pub use scene::{CompiledGpuScene, GpuInstance, compile_frame_scene};
pub use text::{FontFamily, GlyphAtlas};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sliver_host_core::HostCore;
use std::path::Path;
use std::time::Instant;

/// Cross-platform `SurfaceHost` trait isolating OS display backends
/// (Linux DRM/KMS, Windows Win32/DX12 Shell, macOS Metal Kiosk, Headless Vulkan).
pub trait SurfaceHost {
    fn deployment_mode_name(&self) -> &'static str;
    fn viewport_size(&self) -> (u32, u32);
    fn present_frame(&mut self, host: &mut HostCore) -> Result<FrameStats>;
}

/// Per-frame telemetry proving 120 FPS (<8.3ms) budget compliance.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FrameStats {
    pub layout_us: u64,
    pub scene_compile_us: u64,
    pub gpu_submit_us: u64,
    pub total_frame_ms: f64,
    pub guest_instances: usize,
    pub chrome_instances: usize,
    pub a11y_nodes: usize,
}

/// Complete high-speed frame coordinator combining `DirtyLayoutEngine`, `GlyphAtlas`,
/// `CompiledGpuScene`, `AccessKit`, and `WgpuVectorRenderer`.
pub struct SliverFrameRenderer {
    pub gpu: WgpuVectorRenderer,
    pub layout: DirtyLayoutEngine,
    pub atlas: GlyphAtlas,
    pub scene: CompiledGpuScene,
}

impl SliverFrameRenderer {
    pub fn new_blocking(format: wgpu::TextureFormat) -> Result<Self> {
        let gpu = pollster::block_on(WgpuVectorRenderer::new(format))?;
        Ok(Self {
            gpu,
            layout: DirtyLayoutEngine::new(),
            atlas: GlyphAtlas::new(),
            scene: CompiledGpuScene::default(),
        })
    }

    pub fn new_headless_rgba() -> Result<Self> {
        Self::new_blocking(wgpu::TextureFormat::Rgba8Unorm)
    }

    /// Executes Layout -> Scene Compilation -> AccessKit Sync -> GPU Render onto `target_view`,
    /// clearing arena dirty flags once committed.
    pub fn render_view_frame(
        &mut self,
        host: &mut HostCore,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> FrameStats {
        let t_frame = Instant::now();

        let t_layout = Instant::now();
        self.layout
            .resolve_layout(host.arena(), &host.state, width, height);
        let layout_us = t_layout.elapsed().as_micros() as u64;

        let t_scene = Instant::now();
        compile_frame_scene(
            host,
            &self.layout,
            &mut self.atlas,
            width,
            height,
            &mut self.scene,
        );
        let a11y_tree = build_accesskit_tree_update(host, &self.layout);
        let scene_compile_us = t_scene.elapsed().as_micros() as u64;

        let t_gpu = Instant::now();
        self.gpu
            .render_to_view(target_view, width, height, &mut self.atlas, &self.scene);
        let gpu_submit_us = t_gpu.elapsed().as_micros() as u64;

        host.arena_mut().clear_all_dirty();
        let total_frame_ms = t_frame.elapsed().as_secs_f64() * 1000.0;
        host.chrome.last_frame_ms = total_frame_ms;

        FrameStats {
            layout_us,
            scene_compile_us,
            gpu_submit_us,
            total_frame_ms,
            guest_instances: self.scene.guest_instances.len(),
            chrome_instances: self.scene.trusted_chrome_instances.len(),
            a11y_nodes: a11y_tree.nodes.len(),
        }
    }

    /// Renders a high-resolution PNG screenshot directly on the Vulkan/DX12/Metal GPU.
    pub fn render_png_snapshot(
        &mut self,
        host: &mut HostCore,
        width: u32,
        height: u32,
        out_path: impl AsRef<Path>,
    ) -> Result<FrameStats> {
        let t_frame = Instant::now();
        let t_layout = Instant::now();
        self.layout
            .resolve_layout(host.arena(), &host.state, width, height);
        let layout_us = t_layout.elapsed().as_micros() as u64;

        let t_scene = Instant::now();
        compile_frame_scene(
            host,
            &self.layout,
            &mut self.atlas,
            width,
            height,
            &mut self.scene,
        );
        let a11y_tree = build_accesskit_tree_update(host, &self.layout);
        let scene_compile_us = t_scene.elapsed().as_micros() as u64;

        let t_gpu = Instant::now();
        self.gpu.save_offscreen_png(
            width,
            height,
            &mut self.atlas,
            &self.scene,
            out_path,
        )?;
        let gpu_submit_us = t_gpu.elapsed().as_micros() as u64;

        host.arena_mut().clear_all_dirty();
        let total_frame_ms = t_frame.elapsed().as_secs_f64() * 1000.0;
        host.chrome.last_frame_ms = total_frame_ms;

        Ok(FrameStats {
            layout_us,
            scene_compile_us,
            gpu_submit_us,
            total_frame_ms,
            guest_instances: self.scene.guest_instances.len(),
            chrome_instances: self.scene.trusted_chrome_instances.len(),
            a11y_nodes: a11y_tree.nodes.len(),
        })
    }
}
