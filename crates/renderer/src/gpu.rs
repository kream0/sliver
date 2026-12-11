use crate::layout::TRUSTED_CHROME_HEIGHT;
use crate::scene::{CompiledGpuScene, GpuInstance};
use crate::text::{ATLAS_SIZE, GlyphAtlas};
use anyhow::{Context, Result};
use bytemuck::{Pod, Zeroable};
use image::{ImageBuffer, Rgba};
use std::path::Path;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ViewportUniform {
    screen_size: [f32; 2],
    _pad: [f32; 2],
}

/// Real cross-platform `wgpu` v31 (Vulkan 1.4 / DX12 / Metal / Linux DRM) GPU Vector & Glyph Engine.
pub struct WgpuVectorRenderer {
    pub instance: wgpu::Instance,
    pub adapter_name: String,
    pub backend_name: String,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    glyph_texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    instance_buf: wgpu::Buffer,
    instance_capacity: usize,
    target_format: wgpu::TextureFormat,
}

impl WgpuVectorRenderer {
    /// Initializes a real Vulkan / DX12 / Metal GPU adapter and compiles the WGSL SDF/Vector/Glyph Uber-Shader.
    pub async fn new(target_format: wgpu::TextureFormat) -> Result<Self> {
        let instance = wgpu::Instance::default();

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .context("No Vulkan/DX12/Metal wgpu adapter available")?;

        let info = adapter.get_info();
        let adapter_name = info.name.clone();
        let backend_name = format!("{:?}", info.backend);

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("sliver-gpu-device"),
                ..Default::default()
            })
            .await
            .context("Failed to request wgpu Device & Queue")?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sliver-uber-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders.wgsl").into()),
        });

        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sliver-viewport-uniform"),
            contents: bytemuck::bytes_of(&ViewportUniform {
                screen_size: [1920.0, 1080.0],
                _pad: [0.0, 0.0],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let glyph_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sliver-glyph-atlas-r8"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let glyph_view = glyph_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let glyph_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sliver-glyph-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sliver-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sliver-bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&glyph_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&glyph_sampler),
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sliver-pipeline-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let instance_attributes = wgpu::vertex_attr_array![
            0 => Float32x4,
            1 => Float32x4,
            2 => Float32x4,
            3 => Float32x4,
            4 => Float32x4,
            5 => Float32x4,
        ];

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sliver-sdf-vector-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuInstance>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &instance_attributes,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let initial_cap = 8192usize;
        let instance_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sliver-instance-vbo"),
            size: (initial_cap * std::mem::size_of::<GpuInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            instance,
            adapter_name,
            backend_name,
            device,
            queue,
            pipeline,
            uniform_buf,
            glyph_texture,
            bind_group,
            instance_buf,
            instance_capacity: initial_cap,
            target_format,
        })
    }

    pub fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Encodes the two hardware-scissor-separated GPU passes (Guest Workspace + Non-Spoofable Host Chrome)
    /// onto any `wgpu::TextureView` (window swapchain, DRM scanout surface, or offscreen texture).
    /// `width` and `height` are the target's physical pixels; the scene is in logical pixels,
    /// `scale` physical pixels each (2.0 on a Retina display, 1.0 offscreen).
    pub fn render_to_view(
        &mut self,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        scale: f32,
        atlas: &mut GlyphAtlas,
        scene: &CompiledGpuScene,
    ) {
        if atlas.dirty {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.glyph_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &atlas.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ATLAS_SIZE),
                    rows_per_image: Some(ATLAS_SIZE),
                },
                wgpu::Extent3d {
                    width: ATLAS_SIZE,
                    height: ATLAS_SIZE,
                    depth_or_array_layers: 1,
                },
            );
            atlas.dirty = false;
        }

        self.queue.write_buffer(
            &self.uniform_buf,
            0,
            // The shader maps logical pixels to clip space: the GPU scales the scene up to the target.
            bytemuck::bytes_of(&ViewportUniform {
                screen_size: [width as f32 / scale, height as f32 / scale],
                _pad: [0.0, 0.0],
            }),
        );

        let guest_len = scene.guest_instances.len();
        let chrome_len = scene.trusted_chrome_instances.len();
        let total = guest_len + chrome_len;

        if total > self.instance_capacity {
            self.instance_capacity = total.next_power_of_two().max(1024);
            self.instance_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sliver-instance-vbo-grown"),
                size: (self.instance_capacity * std::mem::size_of::<GpuInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }

        if total > 0 {
            let mut combined = Vec::with_capacity(total);
            combined.extend_from_slice(&scene.guest_instances);
            combined.extend_from_slice(&scene.trusted_chrome_instances);
            self.queue
                .write_buffer(&self.instance_buf, 0, bytemuck::cast_slice(&combined));
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("sliver-frame-encoder"),
            });

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sliver-two-tier-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.043,
                            g: 0.051,
                            b: 0.075,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            rpass.set_pipeline(&self.pipeline);
            rpass.set_bind_group(0, &self.bind_group, &[]);
            rpass.set_vertex_buffer(0, self.instance_buf.slice(..));

            // Hardware Scissor Pass 1: Guest Generated Workspace (physically unable to paint over Host Bar!)
            // The scissor works in physical pixels of the target.
            let chrome_y = ((TRUSTED_CHROME_HEIGHT * scale).round() as u32).min(height);
            if guest_len > 0 && height > chrome_y {
                rpass.set_scissor_rect(0, chrome_y, width, height - chrome_y);
                rpass.draw(0..6, 0..(guest_len as u32));
            }

            // Hardware Scissor Pass 2: Non-Spoofable Trusted Host Chrome & Capability Gate Overlay
            if chrome_len > 0 {
                rpass.set_scissor_rect(0, 0, width, height);
                rpass.draw(0..6, (guest_len as u32)..(total as u32));
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
    }

    /// Renders a complete RGBA8 frame on the GPU and downloads pixels to CPU memory (for PNG snapshots & headless Studio).
    pub fn render_offscreen_rgba(
        &mut self,
        width: u32,
        height: u32,
        atlas: &mut GlyphAtlas,
        scene: &CompiledGpuScene,
    ) -> Result<Vec<u8>> {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sliver-offscreen-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        self.render_to_view(&view, width, height, 1.0, atlas, scene);

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded_bpr = width * 4;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;

        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sliver-readback"),
            size: (padded_bpr * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(std::iter::once(encoder.finish()));

        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });

        let mapped = slice.get_mapped_range()?;
        let mut rgba = Vec::with_capacity((unpadded_bpr * height) as usize);
        for row in 0..height {
            let start = (row * padded_bpr) as usize;
            rgba.extend_from_slice(&mapped[start..start + unpadded_bpr as usize]);
        }
        drop(mapped);
        readback.unmap();

        Ok(rgba)
    }

    pub fn save_offscreen_png(
        &mut self,
        width: u32,
        height: u32,
        atlas: &mut GlyphAtlas,
        scene: &CompiledGpuScene,
        out_path: impl AsRef<Path>,
    ) -> Result<()> {
        let rgba = self.render_offscreen_rgba(width, height, atlas, scene)?;
        if let Some(parent) = out_path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_raw(width, height, rgba).context("Invalid RGBA dimensions")?;
        img.save(out_path.as_ref())?;
        Ok(())
    }
}
