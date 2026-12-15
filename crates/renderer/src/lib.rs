pub mod a11y;
pub mod canvas;
pub mod field;
pub mod gpu;
pub mod interact;
pub mod layout;
mod polyfill;
pub mod shader;
pub mod scene;
pub mod screen;
pub mod text;

pub use a11y::build_accesskit_tree_update;
pub use canvas::{CanvasView, canvas_handler};
pub use field::{
    BAR_TEXT_SIZE, INPUT_TEXT_SIZE, SETUP_TEXT_SIZE, char_index_at, command_bar_text_box,
    input_text_box, scroll_to_caret, setup_field_text_box,
};
pub use gpu::WgpuVectorRenderer;
pub use layout::{
    DirtyLayoutEngine, HISTORY_WIDTH, HOST_COMMAND_BAR_MIN_WIDTH, HistoryCardGeometry,
    HistoryGeometry, HitRegion, LayoutBox, SetupPanelGeometry, history_first_for_latest,
    history_button_rect, history_geometry, history_width, wrap_chars,
    TRUSTED_CHROME_HEIGHT, capability_modal_buttons, capability_modal_rect, host_command_bar_rect,
    setup_panel_geometry,
};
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
        let atlas = GlyphAtlas::new();
        let mut layout = DirtyLayoutEngine::new();
        layout.text = atlas.metrics();
        Ok(Self {
            gpu,
            layout,
            atlas,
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
        self.render_view_frame_scaled(host, target_view, width, height, 1.0)
    }

    /// Same as `render_view_frame` on a HiDPI target: `width` and `height` are physical pixels,
    /// `scale` is the display scale factor. Layout, hit regions and scene use logical pixels
    /// (`physical / scale`), so a 2x display shows the widgets at their intended size.
    pub fn render_view_frame_scaled(
        &mut self,
        host: &mut HostCore,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        scale: f32,
    ) -> FrameStats {
        let t_frame = Instant::now();
        let scale = if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 };
        self.atlas.set_raster_scale(scale);
        let logical_w = ((width as f32) / scale).round().max(1.0) as u32;
        let logical_h = ((height as f32) / scale).round().max(1.0) as u32;

        let t_layout = Instant::now();
        // The history column takes the right of the window; the workspace gets the rest.
        let guest_w = logical_w - history_width(&host.chrome.history, logical_w as f32) as u32;
        self.layout.scroll_y = host.chrome.scroll_y;
        self.layout
            .resolve_layout(host.arena(), &host.state, guest_w, logical_h);
        host.chrome.scroll_y = self.layout.scroll();
        let layout_us = t_layout.elapsed().as_micros() as u64;

        let t_scene = Instant::now();
        compile_frame_scene(
            host,
            &self.layout,
            &mut self.atlas,
            logical_w,
            logical_h,
            &mut self.scene,
        );
        let a11y_tree = build_accesskit_tree_update(host, &self.layout);
        let scene_compile_us = t_scene.elapsed().as_micros() as u64;

        let t_gpu = Instant::now();
        self.gpu.render_to_view(
            target_view,
            width,
            height,
            scale,
            &mut self.atlas,
            &self.scene,
        );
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
    pub fn probe_shaders(&mut self, host: &mut HostCore, width: u32, height: u32) -> Result<Vec<crate::shader::ShaderProbe>> {
        use crate::shader::{ShaderProbe, changed_share, edge_count, is_flat, with_other_data, with_other_pointer};
        self.atlas.set_raster_scale(1.0);
        let guest_w = width - history_width(&host.chrome.history, width as f32) as u32;
        let (top, bottom) = (TRUSTED_CHROME_HEIGHT, height as f32);
        let mut scroll = host.chrome.scroll_y;
        let mut probes = Vec::new();
        let mut i = 0;
        let mut scrolled_to = None;
        loop {
            self.layout.scroll_y = scroll;
            self.layout.resolve_layout(host.arena(), &host.state, guest_w, height);
            compile_frame_scene(host, &self.layout, &mut self.atlas, width, height, &mut self.scene);
            let Some(d) = self.scene.shaders.get(i).cloned() else { break };
            let outside = d.rect.y < top || d.rect.y + d.rect.height > bottom;
            if outside && scrolled_to != Some(i) {
                scrolled_to = Some(i);
                scroll = (scroll + d.rect.y - top - 8.0).max(0.0);
                continue;
            }
            i += 1;
            let visible = (d.rect.y + d.rect.height).min(bottom) - d.rect.y.max(top);
            if visible < 48.0 || self.gpu.shader_failure(d.key).is_some() {
                continue;
            }
            let i = i - 1;
            let base = self.gpu.render_offscreen_rgba(width, height, &mut self.atlas, &self.scene)?;
            let flat = is_flat(&base, width, height, d.rect, TRUSTED_CHROME_HEIGHT);
            // the same frame with and without this shader, best of two: the difference is its cost
            let mut bare = self.scene.clone();
            bare.shaders.remove(i);
            let (mut with, mut without) = (f32::MAX, f32::MAX);
            for _ in 0..2 {
                let t = Instant::now();
                self.gpu.render_offscreen_rgba(width, height, &mut self.atlas, &self.scene)?;
                with = with.min(t.elapsed().as_secs_f32() * 1000.0);
                let t = Instant::now();
                self.gpu.render_offscreen_rgba(width, height, &mut self.atlas, &bare)?;
                without = without.min(t.elapsed().as_secs_f32() * 1000.0);
            }
            let pixels = (d.rect.width * d.rect.height).min(self.gpu.shader_pixel_budget).max(1.0);
            let ms_per_mpx = (with - without).max(0.0) / (pixels / 1_000_000.0);
            let mut still = |other: crate::shader::ShaderDraw| -> Result<bool> {
                let mut scene = self.scene.clone();
                scene.shaders[i] = other;
                let rgba = self.gpu.render_offscreen_rgba(width, height, &mut self.atlas, &scene)?;
                Ok(changed_share(&base, &rgba, width, height, d.rect, TRUSTED_CHROME_HEIGHT) < 0.002)
            };
            let ignores_data = d.inputs + d.series > 0 && still(with_other_data(&d))?;
            let ignores_pointer = d.reads_pointer && still(with_other_pointer(&d))?;
            // ray-marched scene: outlines expected, a smooth background means the camera misses the objects
            let no_shape = d.ray_scene && !flat && edge_count(&base, width, height, d.rect, TRUSTED_CHROME_HEIGHT) < 12;
            probes.push(ShaderProbe { name: d.name.clone(), flat, no_shape, ignores_data, ignores_pointer, ms_per_mpx });
        }
        self.layout.scroll_y = host.chrome.scroll_y;
        Ok(probes)
    }

    pub fn render_png_snapshot(
        &mut self,
        host: &mut HostCore,
        width: u32,
        height: u32,
        out_path: impl AsRef<Path>,
    ) -> Result<FrameStats> {
        let t_frame = Instant::now();
        // A PNG is rendered at 1 physical pixel per logical pixel, whatever the display.
        self.atlas.set_raster_scale(1.0);
        let t_layout = Instant::now();
        let guest_w = width - history_width(&host.chrome.history, width as f32) as u32;
        self.layout.scroll_y = host.chrome.scroll_y;
        self.layout
            .resolve_layout(host.arena(), &host.state, guest_w, height);
        host.chrome.scroll_y = self.layout.scroll();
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
