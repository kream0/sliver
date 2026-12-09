use crate::SliverRuntime;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sliver_host_core::{HostCore, UiEvent};
use sliver_renderer::{FrameStats, SliverFrameRenderer, SurfaceHost};
use sliver_ui_dsl::WidgetKind;
use std::path::Path;
use std::sync::Arc;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Fullscreen, Window, WindowAttributes, WindowId},
};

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

/// Native Cross-Platform Desktop / Borderless Fullscreen Kiosk Host (`winit` + `wgpu` Swapchain)
/// supporting Linux Wayland/X11, Windows Win32+DX12 Shell Launcher, and macOS Metal Kiosk.
pub struct DesktopKioskWindowApp {
    pub runtime: SliverRuntime,
    pub borderless_kiosk: bool,
    window: Option<Arc<Window>>,
    surface: Option<wgpu::Surface<'static>>,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    renderer: Option<SliverFrameRenderer>,
    cursor_pos: (f32, f32),
}

impl DesktopKioskWindowApp {
    pub fn new(runtime: SliverRuntime, borderless_kiosk: bool) -> Self {
        Self {
            runtime,
            borderless_kiosk,
            window: None,
            surface: None,
            surface_config: None,
            renderer: None,
            cursor_pos: (0.0, 0.0),
        }
    }

    pub fn run(mut self) -> Result<()> {
        let event_loop = EventLoop::new()?;
        event_loop.run_app(&mut self)?;
        Ok(())
    }
}

impl ApplicationHandler for DesktopKioskWindowApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = WindowAttributes::default()
            .with_title(self.runtime.host.chrome.workspace_title.clone())
            .with_inner_size(LogicalSize::new(1440.0, 900.0));
        if self.borderless_kiosk {
            attrs = attrs
                .with_decorations(false)
                .with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let Ok(win) = event_loop.create_window(attrs) else {
            return;
        };
        let win = Arc::new(win);
        let size = win.inner_size();

        let Ok(renderer) = SliverFrameRenderer::new_blocking(wgpu::TextureFormat::Bgra8Unorm) else {
            return;
        };
        let Ok(surface) = renderer.gpu.instance.create_surface(Arc::clone(&win)) else {
            return;
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: wgpu::TextureFormat::Bgra8Unorm,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&renderer.gpu.device, &config);

        self.window = Some(win);
        self.surface = Some(surface);
        self.surface_config = Some(config);
        self.renderer = Some(renderer);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_pos = (position.x as f32, position.y as f32);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (cx, cy) = self.cursor_pos;
                if let Some(renderer) = &self.renderer {
                    let hit = renderer
                        .layout
                        .hit_regions
                        .iter()
                        .rev()
                        .find(|h| h.rect.contains(cx, cy))
                        .cloned();
                    if let Some(h) = hit {
                        let evt = match h.kind {
                            WidgetKind::Toggle | WidgetKind::Checkbox => {
                                h.bound_pointer.map(|pointer| UiEvent::ToggleFlipped { pointer })
                            }
                            WidgetKind::Slider => h.bound_pointer.map(|pointer| {
                                let ratio = ((cx - h.rect.x) / h.rect.width.max(1.0)).clamp(0.0, 1.0);
                                UiEvent::SliderChanged {
                                    pointer,
                                    value: (ratio as f64) * 500.0,
                                }
                            }),
                            WidgetKind::Button => h.action_name.map(|action_name| {
                                UiEvent::ActionInvoked {
                                    action_name,
                                    args: serde_json::json!({}),
                                }
                            }),
                            _ => None,
                        };
                        if let Some(e) = evt {
                            let _ = pollster::block_on(self.runtime.dispatch_event(e));
                            if let Some(w) = &self.window {
                                w.request_redraw();
                            }
                        }
                    }
                }
            }
            WindowEvent::Resized(new_size) => {
                if let (Some(surface), Some(cfg), Some(renderer)) = (
                    &self.surface,
                    &mut self.surface_config,
                    &self.renderer,
                ) {
                    cfg.width = new_size.width.max(1);
                    cfg.height = new_size.height.max(1);
                    surface.configure(&renderer.gpu.device, cfg);
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                if let (Some(surface), Some(cfg), Some(renderer)) = (
                    &self.surface,
                    &self.surface_config,
                    &mut self.renderer,
                ) {
                    if let wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) =
                        surface.get_current_texture()
                    {
                        let view = frame
                            .texture
                            .create_view(&wgpu::TextureViewDescriptor::default());
                        let _ = renderer.render_view_frame(
                            &mut self.runtime.host,
                            &view,
                            cfg.width,
                            cfg.height,
                        );
                        renderer.gpu.queue.present(frame);
                    }
                }
            }
            _ => {}
        }
    }
}
