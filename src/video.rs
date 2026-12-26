//! GPU presentation of the planar I420 frames libVLC hands us.
//!
//! This is only used by the no-HWND fallback path (`TWITCHY_NO_HWND` or when
//! the native child window cannot be created). Each I420 plane is uploaded
//! as-is into its own single-channel texture and converted YUV -> RGB in a
//! fragment shader, so the CPU never expands frames to RGBA.

use eframe::egui_wgpu::{self, wgpu};
use egui::epaint::PaintCallbackInfo;

use crate::vlc::VideoFrame;

const SHADER: &str = r#"
struct Uniforms {
    frame: vec2<f32>,
    chroma: vec2<f32>,
};

@group(0) @binding(0) var luma_texture: texture_2d<f32>;
@group(0) @binding(1) var u_texture: texture_2d<f32>;
@group(0) @binding(2) var v_texture: texture_2d<f32>;
@group(0) @binding(3) var<uniform> uniforms: Uniforms;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> VertexOutput {
    var points = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let point = points[index];
    var out: VertexOutput;
    out.position = vec4<f32>(point, 0.0, 1.0);
    // The render pass viewport is the video rect, so this covers it exactly.
    out.uv = vec2<f32>((point.x + 1.0) * 0.5, 1.0 - (point.y + 1.0) * 0.5);
    return out;
}

fn linear_from_gamma(value: vec3<f32>) -> vec3<f32> {
    let cutoff = value < vec3<f32>(0.04045);
    let lower = value / vec3<f32>(12.92);
    let higher = pow((value + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

// BT.709 limited range, which is what Twitch declares for its H.264 streams.
fn yuv_to_rgb(luma: f32, u: f32, v: f32) -> vec3<f32> {
    let y = max(luma * 255.0 - 16.0, 0.0) * 1.164383;
    let cb = u * 255.0 - 128.0;
    let cr = v * 255.0 - 128.0;
    let red = y + 1.792741 * cr;
    let green = y - 0.213249 * cb - 0.532909 * cr;
    let blue = y + 2.112402 * cb;
    return clamp(vec3<f32>(red, green, blue) / 255.0, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn sample_color(uv: vec2<f32>) -> vec3<f32> {
    let luma_size = vec2<i32>(uniforms.frame);
    let chroma_size = vec2<i32>(uniforms.chroma);
    let pixel = clamp(
        vec2<i32>(floor(uv * uniforms.frame)),
        vec2<i32>(0),
        luma_size - vec2<i32>(1),
    );
    let chroma = clamp(pixel / vec2<i32>(2), vec2<i32>(0), chroma_size - vec2<i32>(1));
    let luma = textureLoad(luma_texture, pixel, 0).r;
    let u = textureLoad(u_texture, chroma, 0).r;
    let v = textureLoad(v_texture, chroma, 0).r;
    return yuv_to_rgb(luma, u, v);
}

@fragment
fn fragment_srgb_target(in: VertexOutput) -> @location(0) vec4<f32> {
    // The swapchain is sRGB, so hand the GPU linear values and let it encode.
    return vec4<f32>(linear_from_gamma(sample_color(in.uv)), 1.0);
}

@fragment
fn fragment_gamma_target(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(sample_color(in.uv), 1.0);
}
"#;

/// Per-frame GPU state, kept in `CallbackResources` so it survives repaints.
pub struct VideoRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    luma_texture: wgpu::Texture,
    u_texture: wgpu::Texture,
    v_texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
    ready: bool,
}

fn plane_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("twitchy-video-plane"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

impl VideoRenderer {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("twitchy-video-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("twitchy-video-layout"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("twitchy-video-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let entry_point = if target_format.is_srgb() {
            "fragment_srgb_target"
        } else {
            "fragment_gamma_target"
        };

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("twitchy-video-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(entry_point),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("twitchy-video-uniform"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let luma_texture = plane_texture(device, 1, 1);
        let u_texture = plane_texture(device, 1, 1);
        let v_texture = plane_texture(device, 1, 1);
        let bind_group = Self::bind_group(
            device,
            &bind_group_layout,
            &luma_texture,
            &u_texture,
            &v_texture,
            &uniform,
        );

        Self {
            pipeline,
            bind_group_layout,
            uniform,
            luma_texture,
            u_texture,
            v_texture,
            bind_group,
            width: 0,
            height: 0,
            ready: false,
        }
    }

    fn bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        luma: &wgpu::Texture,
        u: &wgpu::Texture,
        v: &wgpu::Texture,
        uniform: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        let luma_view = luma.create_view(&wgpu::TextureViewDescriptor::default());
        let u_view = u.create_view(&wgpu::TextureViewDescriptor::default());
        let v_view = v.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("twitchy-video-bind-group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&luma_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&u_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&v_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
    }

    /// Copies one packed I420 frame (Y, then U, then V) into the plane textures.
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &VideoFrame) {
        let width = frame.width as u32;
        let height = frame.height as u32;
        if width == 0 || height == 0 {
            return;
        }
        let chroma_width = width.div_ceil(2);
        let chroma_height = height.div_ceil(2);
        let luma_len = (width * height) as usize;
        let chroma_len = (chroma_width * chroma_height) as usize;
        if frame.data.len() < luma_len + 2 * chroma_len {
            return;
        }

        if self.width != width || self.height != height {
            self.luma_texture = plane_texture(device, width, height);
            self.u_texture = plane_texture(device, chroma_width, chroma_height);
            self.v_texture = plane_texture(device, chroma_width, chroma_height);
            self.bind_group = Self::bind_group(
                device,
                &self.bind_group_layout,
                &self.luma_texture,
                &self.u_texture,
                &self.v_texture,
                &self.uniform,
            );
            self.width = width;
            self.height = height;
        }

        let upload_plane = |texture: &wgpu::Texture,
                            bytes: &[u8],
                            plane_width: u32,
                            plane_height: u32| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(plane_width),
                    rows_per_image: Some(plane_height),
                },
                wgpu::Extent3d {
                    width: plane_width,
                    height: plane_height,
                    depth_or_array_layers: 1,
                },
            );
        };
        let (luma, chroma) = frame.data.split_at(luma_len);
        let (u, v) = chroma.split_at(chroma_len);
        upload_plane(&self.luma_texture, luma, width, height);
        upload_plane(&self.u_texture, u, chroma_width, chroma_height);
        upload_plane(&self.v_texture, v, chroma_width, chroma_height);

        let mut uniforms = [0u8; 16];
        uniforms[0..4].copy_from_slice(&(width as f32).to_le_bytes());
        uniforms[4..8].copy_from_slice(&(height as f32).to_le_bytes());
        uniforms[8..12].copy_from_slice(&(chroma_width as f32).to_le_bytes());
        uniforms[12..16].copy_from_slice(&(chroma_height as f32).to_le_bytes());
        queue.write_buffer(&self.uniform, 0, &uniforms);
        self.ready = true;
    }

    /// Called when playback stops so a stale frame is not left on screen.
    pub fn clear(&mut self) {
        self.ready = false;
    }
}

/// Paints the current video frame into the video rectangle.
pub struct VideoPaint;

impl egui_wgpu::CallbackTrait for VideoPaint {
    fn paint(
        &self,
        _info: PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(renderer) = callback_resources.get::<VideoRenderer>() else {
            return;
        };
        if !renderer.ready {
            return;
        }
        render_pass.set_pipeline(&renderer.pipeline);
        render_pass.set_bind_group(0, &renderer.bind_group, &[]);
        render_pass.draw(0..3, 0..1);
    }
}

/// Builds the egui paint callback for the video rect.
pub fn callback(rect: egui::Rect) -> egui::PaintCallback {
    egui_wgpu::Callback::new_paint_callback(rect, VideoPaint)
}

/// Convenience: the shape to add to a painter.
pub fn shape(rect: egui::Rect) -> egui::Shape {
    egui::Shape::Callback(callback(rect))
}
