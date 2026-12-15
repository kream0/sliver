use crate::layout::TRUSTED_CHROME_HEIGHT;
use crate::scene::{CompiledGpuScene, GpuInstance};
use crate::text::{ATLAS_SIZE, GlyphAtlas};
use anyhow::{Context, Result};
use bytemuck::{Pod, Zeroable};
use image::{ImageBuffer, Rgba};
use std::collections::HashMap;
use std::path::Path;
use wgpu::util::DeviceExt;

const FULLSCREEN_VS: &str = "@vertex
fn vs_fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}
";

// a raymarched scene costs per pixel: a big Retina box renders at most this many, then scales up
pub const SHADER_PIXEL_BUDGET: f32 = 1_300_000.0;

const BLIT_WGSL: &str = "struct BlitOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex
fn vs_blit(@builtin(vertex_index) i: u32) -> BlitOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: BlitOut;
    o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}
@group(0) @binding(0) var blit_tex: texture_2d<f32>;
@group(0) @binding(1) var blit_sampler: sampler;
@fragment
fn fs_blit(i: BlitOut) -> @location(0) vec4<f32> {
    return textureSample(blit_tex, blit_sampler, i.uv);
}
";

/// GPU buffers of one shader drawn in a frame (the n-th shader uses the n-th slot).
struct ShaderSlot {
    uniform: wgpu::Buffer,
    data: wgpu::Buffer,
    data_cap: usize,
    bind_group: wgpu::BindGroup,
    target: Option<ShaderTarget>,
}

/// The texture a shader renders into, then drawn scaled into its box.
struct ShaderTarget {
    size: (u32, u32),
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    blit: wgpu::BindGroup,
}

/// Size of the texture a shader box renders into, in pixels.
fn shader_render_size(rect: crate::layout::LayoutBox, scale: f32, budget: f32) -> (u32, u32) {
    let (w, h) = ((rect.width * scale).max(1.0), (rect.height * scale).max(1.0));
    let f = (budget / (w * h)).sqrt().min(1.0);
    ((w * f).round().clamp(1.0, 4096.0) as u32, (h * f).round().clamp(1.0, 4096.0) as u32)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ViewportUniform {
    screen_size: [f32; 2],
    _pad: [f32; 2],
}

/// Real cross-platform `wgpu` v31 (Vulkan 1.4 / DX12 / Metal / Linux DRM) GPU Vector & Glyph Engine.
pub struct WgpuVectorRenderer {
    /// Most pixels a shader box renders; the window lowers it while frames are slow.
    pub shader_pixel_budget: f32,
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
    shader_bgl: wgpu::BindGroupLayout,
    shader_layout: wgpu::PipelineLayout,
    shader_vs: wgpu::ShaderModule,
    blit_bgl: wgpu::BindGroupLayout,
    blit_pipeline: wgpu::RenderPipeline,
    blit_sampler: wgpu::Sampler,
    /// Pipelines of model-written shaders by source key, or why the GPU refused one.
    shader_pipelines: HashMap<u64, Result<wgpu::RenderPipeline, String>>,
    shader_slots: Vec<ShaderSlot>,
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

        let shader_entry = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let shader_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sliver-shader-bgl"),
            entries: &[
                shader_entry(0, wgpu::BufferBindingType::Uniform),
                shader_entry(1, wgpu::BufferBindingType::Storage { read_only: true }),
            ],
        });
        let shader_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sliver-shader-layout"),
            bind_group_layouts: &[Some(&shader_bgl)],
            immediate_size: 0,
        });
        let shader_vs = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sliver-shader-vs"),
            source: wgpu::ShaderSource::Wgsl(FULLSCREEN_VS.into()),
        });

        let blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sliver-blit-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let blit_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sliver-blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });
        let blit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sliver-blit-layout"),
            bind_group_layouts: &[Some(&blit_bgl)],
            immediate_size: 0,
        });
        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sliver-blit-pipeline"),
            layout: Some(&blit_layout),
            vertex: wgpu::VertexState {
                module: &blit_module,
                entry_point: Some("vs_blit"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &blit_module,
                entry_point: Some("fs_blit"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    // the shader texture holds color times coverage (rounded corners)
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let blit_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sliver-blit-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Ok(Self {
            shader_pixel_budget: SHADER_PIXEL_BUDGET,
            shader_bgl,
            shader_layout,
            shader_vs,
            blit_bgl,
            blit_pipeline,
            blit_sampler,
            shader_pipelines: HashMap::new(),
            shader_slots: Vec::new(),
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

    /// Why the GPU refused a shader that naga accepted, by source key.
    pub fn shader_failure(&self, key: u64) -> Option<&str> {
        match self.shader_pipelines.get(&key) {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    /// Builds the pipeline of a model-written shader once, inside error scopes: a shader the
    /// GPU refuses is recorded, never a panic.
    fn ensure_shader_pipeline(&mut self, key: u64, module: &naga::Module) {
        if self.shader_pipelines.contains_key(&key) {
            return;
        }
        let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let fs = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sliver-model-shader"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module.clone())),
        });
        let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sliver-model-shader-pipeline"),
            layout: Some(&self.shader_layout),
            vertex: wgpu::VertexState {
                module: &self.shader_vs,
                entry_point: Some("vs_fullscreen"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &fs,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.target_format,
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
        let validation = pollster::block_on(validation.pop());
        let internal = pollster::block_on(internal.pop());
        let result = match validation.or(internal) {
            Some(e) => {
                let mut text = e.to_string();
                text.truncate(400);
                eprintln!("SLIVER shader: the GPU refused a shader: {}", text.lines().next().unwrap_or_default());
                crate::shader::record_gpu_failure(key, &text);
                Err(text)
            }
            None => Ok(pipeline),
        };
        if self.shader_pipelines.len() > 64 {
            self.shader_pipelines.clear();
        }
        self.shader_pipelines.insert(key, result);
    }

    fn upload_shaders(&mut self, draws: &[crate::shader::ShaderDraw], scale: f32) {
        for (i, d) in draws.iter().enumerate() {
            let floats = d.data.len().max(4);
            if self.shader_slots.get(i).is_none_or(|s| s.data_cap < floats) {
                let cap = floats.next_power_of_two();
                let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("sliver-shader-uniform"),
                    size: std::mem::size_of::<crate::shader::ShaderUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let data = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("sliver-shader-data"),
                    size: (cap * 4) as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sliver-shader-bg"),
                    layout: &self.shader_bgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: data.as_entire_binding() },
                    ],
                });
                let slot = ShaderSlot { uniform, data, data_cap: cap, bind_group, target: None };
                if i < self.shader_slots.len() {
                    self.shader_slots[i] = slot;
                } else {
                    self.shader_slots.push(slot);
                }
            }
            let size = shader_render_size(d.rect, scale, self.shader_pixel_budget);
            if self.shader_slots[i].target.as_ref().is_none_or(|t| t.size != size) {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("sliver-shader-target"),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.target_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let blit = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sliver-blit-bg"),
                    layout: &self.blit_bgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.blit_sampler) },
                    ],
                });
                self.shader_slots[i].target = Some(ShaderTarget { size, _texture: texture, view, blit });
            }
            // the shader sees its own texture: pixels of that texture, origin at its corner
            let s = size.0 as f32 / d.rect.width.max(1.0);
            let mut u = d.uniform;
            u.resolution = [size.0 as f32, size.1 as f32];
            u.origin = [0.0, 0.0];
            u.radius *= s;
            u.mouse = [u.mouse[0] * s, u.mouse[1] * s, u.mouse[2], u.mouse[3]];
            u.view = [u.view[0] * s, u.view[1] * s, u.view[2], u.view[3]];
            u.srgb = f32::from(u8::from(self.target_format.remove_srgb_suffix() != self.target_format));
            let slot = &self.shader_slots[i];
            self.queue.write_buffer(&slot.uniform, 0, bytemuck::bytes_of(&u));
            if !d.data.is_empty() {
                self.queue.write_buffer(&slot.data, 0, bytemuck::cast_slice(&d.data));
            }
        }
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

        for d in &scene.shaders {
            self.ensure_shader_pipeline(d.key, &d.module);
        }
        self.upload_shaders(&scene.shaders, scale);
        // Any error left while drawing a model-written shader is caught here, not by the panic handler.
        let frame_scope = (!scene.shaders.is_empty()).then(|| self.device.push_error_scope(wgpu::ErrorFilter::Validation));

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("sliver-frame-encoder"),
            });

        for (i, d) in scene.shaders.iter().enumerate() {
            let (Some(Ok(pipeline)), Some(target)) =
                (self.shader_pipelines.get(&d.key), self.shader_slots[i].target.as_ref())
            else {
                continue;
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sliver-shader-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.shader_slots[i].bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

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
                let mut next = 0u32;
                for (i, d) in scene.shaders.iter().enumerate() {
                    let (Some(Ok(_)), Some(target)) =
                        (self.shader_pipelines.get(&d.key), self.shader_slots[i].target.as_ref())
                    else {
                        continue;
                    };
                    let at = (d.at.min(guest_len)) as u32;
                    if at > next {
                        rpass.set_pipeline(&self.pipeline);
                        rpass.set_bind_group(0, &self.bind_group, &[]);
                        rpass.set_vertex_buffer(0, self.instance_buf.slice(..));
                        rpass.set_scissor_rect(0, chrome_y, width, height - chrome_y);
                        rpass.draw(0..6, next..at);
                        next = at;
                    }
                    let x0 = ((d.rect.x * scale).floor().max(0.0) as u32).min(width);
                    let y0 = ((d.rect.y * scale).floor().max(0.0) as u32).clamp(chrome_y, height);
                    let x1 = (((d.rect.x + d.rect.width) * scale).ceil().max(0.0) as u32).min(width);
                    let y1 = (((d.rect.y + d.rect.height) * scale).ceil().max(0.0) as u32).clamp(chrome_y, height);
                    if x1 > x0 && y1 > y0 {
                        let (vx, vy) = ((d.rect.x * scale).round(), (d.rect.y * scale).round());
                        let (vw, vh) = ((d.rect.width * scale).max(1.0), (d.rect.height * scale).max(1.0));
                        // at full size the texture maps pixel to pixel
                        let (vw, vh) = if target.size.0 as f32 >= vw.round() { (target.size.0 as f32, target.size.1 as f32) } else { (vw, vh) };
                        rpass.set_pipeline(&self.blit_pipeline);
                        rpass.set_bind_group(0, &target.blit, &[]);
                        rpass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
                        rpass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
                        rpass.draw(0..3, 0..1);
                        rpass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
                    }
                }
                if (guest_len as u32) > next {
                    rpass.set_pipeline(&self.pipeline);
                    rpass.set_bind_group(0, &self.bind_group, &[]);
                    rpass.set_vertex_buffer(0, self.instance_buf.slice(..));
                    rpass.set_scissor_rect(0, chrome_y, width, height - chrome_y);
                    rpass.draw(0..6, next..(guest_len as u32));
                }
            }

            // Hardware Scissor Pass 2: Non-Spoofable Trusted Host Chrome & Capability Gate Overlay
            if chrome_len > 0 {
                rpass.set_pipeline(&self.pipeline);
                rpass.set_bind_group(0, &self.bind_group, &[]);
                rpass.set_vertex_buffer(0, self.instance_buf.slice(..));
                rpass.set_scissor_rect(0, 0, width, height);
                rpass.draw(0..6, (guest_len as u32)..(total as u32));
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        if let Some(scope) = frame_scope
            && let Some(e) = pollster::block_on(scope.pop())
        {
            let text: String = e.to_string().chars().take(400).collect();
            eprintln!("SLIVER shader: drawing failed: {}", text.lines().next().unwrap_or_default());
            for d in &scene.shaders {
                crate::shader::record_gpu_failure(d.key, &text);
                self.shader_pipelines.insert(d.key, Err(text.clone()));
            }
        }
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
