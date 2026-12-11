use anyhow::Result;
use serde::{Deserialize, Serialize};
use sliver_host_core::HostCore;
use sliver_renderer::{FrameStats, SliverFrameRenderer, SurfaceHost};
use std::path::Path;

/// Detected or requested OS Appliance Deployment Mode (Section 2: One Binary, Three OS Deployment Modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeploymentMode {
    /// Bare-metal Linux DRM/KMS (`/dev/dri/card0`) + `libinput` or `cage` single-app Wayland kiosk.
    LinuxDrmKms,
    /// Desktop / Borderless Fullscreen Kiosk (`winit`: Linux Wayland/X11, Windows Shell Launcher DX12, macOS Metal kiosk).
    DesktopWindowOrKiosk,
    /// Pure Vulkan/Metal/DX12 headless GPU appliance (server, Buildroot CI, or remote studio stream).
    HeadlessGpuAppliance,
}

impl DeploymentMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::LinuxDrmKms => "Linux Bare-Metal DRM/KMS + libinput",
            Self::DesktopWindowOrKiosk => "Native Desktop / Borderless Kiosk Surface",
            Self::HeadlessGpuAppliance => "Headless Vulkan 1.4 wgpu Appliance",
        }
    }
}

/// Probes the current OS environment to select the optimal `SurfaceHost` deployment mode.
pub fn detect_best_deployment_mode(prefer_kiosk: bool) -> DeploymentMode {
    #[cfg(target_os = "linux")]
    {
        let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let has_x11 = std::env::var_os("DISPLAY").is_some();
        if has_wayland || has_x11 {
            return DeploymentMode::DesktopWindowOrKiosk;
        }
        if prefer_kiosk && Path::new("/dev/dri/card0").exists() {
            return DeploymentMode::LinuxDrmKms;
        }
        DeploymentMode::HeadlessGpuAppliance
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = prefer_kiosk;
        DeploymentMode::DesktopWindowOrKiosk
    }
}

/// Headless / Direct-Scanout Vulkan `SurfaceHost` backed by real `wgpu` GPU textures.
pub struct HeadlessGpuSurfaceHost {
    pub mode: DeploymentMode,
    pub width: u32,
    pub height: u32,
    pub renderer: SliverFrameRenderer,
    offscreen_tex: wgpu::Texture,
    offscreen_view: wgpu::TextureView,
}

impl HeadlessGpuSurfaceHost {
    pub fn new(width: u32, height: u32, mode: DeploymentMode) -> Result<Self> {
        let renderer = SliverFrameRenderer::new_headless_rgba()?;
        let offscreen_tex = renderer.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sliver-surface-host-fb"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: renderer.gpu.target_format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let offscreen_view = offscreen_tex.create_view(&wgpu::TextureViewDescriptor::default());

        Ok(Self {
            mode,
            width,
            height,
            renderer,
            offscreen_tex,
            offscreen_view,
        })
    }

    pub fn flat_shaders(&mut self, host: &mut HostCore) -> Result<Vec<String>> {
        self.renderer.flat_shaders(host, self.width, self.height)
    }

    pub fn export_png(&mut self, host: &mut HostCore, path: impl AsRef<Path>) -> Result<FrameStats> {
        self.renderer
            .render_png_snapshot(host, self.width, self.height, path)
    }
}

impl SurfaceHost for HeadlessGpuSurfaceHost {
    fn deployment_mode_name(&self) -> &'static str {
        self.mode.label()
    }

    fn viewport_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn present_frame(&mut self, host: &mut HostCore) -> Result<FrameStats> {
        let _ = &self.offscreen_tex;
        Ok(self.renderer.render_view_frame(
            host,
            &self.offscreen_view,
            self.width,
            self.height,
        ))
    }
}

/// The desktop window lives in `crate::desktop`; this path stays for existing callers.
pub use crate::desktop::{DesktopEvent, DesktopKioskWindowApp};
