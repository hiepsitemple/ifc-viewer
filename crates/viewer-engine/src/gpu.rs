//! Renderer wgpu: vẽ mô hình vào texture riêng (MSAA + depth) rồi egui hiển thị texture đó.
//!
//! - Một vertex buffer lớn + 2 index buffer (đục, trong suốt) → 2 draw call cho cả mô hình.
//! - Trạng thái từng phần tử (ẩn/hiện, đang chọn) nằm trong texture RGBA8 rộng 1024:
//!   đổi trạng thái chỉ cần ghi lại vài trăm KB, không phải dựng lại buffer.

use bytemuck::{Pod, Zeroable};
use eframe::egui_wgpu::{self, wgpu};
use ifc_core::{ModelGeometry, Vertex};
use wgpu::util::DeviceExt;

use crate::section::MAX_PLANES;

pub const STATE_WIDTH: u32 = 1024;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct Globals {
    pub view_proj: [[f32; 4]; 4],
    pub eye: [f32; 4],
    pub planes: [[f32; 4]; MAX_PLANES],
    pub params: [u32; 4],
    pub highlight: [f32; 4],
}

struct Targets {
    size: [u32; 2],
    msaa: Option<wgpu::TextureView>,
    resolve_tex: wgpu::Texture,
    resolve: wgpu::TextureView,
    depth: wgpu::TextureView,
}

/// Ảnh đang được đọc từ GPU về (RGBA8). `try_take` trả ảnh khi GPU đã chép xong.
pub struct Capture {
    buf: wgpu::Buffer,
    size: [u32; 2],
    row: u32,
    ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Capture {
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn try_take(&self, device: &wgpu::Device) -> Option<Vec<u8>> {
        let _ = device.poll(wgpu::PollType::Poll);
        if !self.ready.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        let [w, h] = self.size;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        {
            let Ok(data) = self.buf.slice(..).get_mapped_range() else { return None };
            for y in 0..h as usize {
                let start = y * self.row as usize;
                out.extend_from_slice(&data[start..start + w as usize * 4]);
            }
        }
        self.buf.unmap();
        Some(out)
    }
}

struct ModelBuffers {
    vertices: wgpu::Buffer,
    opaque: wgpu::Buffer,
    opaque_count: u32,
    transparent: wgpu::Buffer,
    transparent_count: u32,
}

pub struct GpuScene {
    opaque_pipeline: wgpu::RenderPipeline,
    transparent_pipeline: wgpu::RenderPipeline,
    ghost_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    state_tex: wgpu::Texture,
    model: Option<ModelBuffers>,
    targets: Option<Targets>,
    texture_id: Option<egui::TextureId>,
    sample_count: u32,
    /// Có phần tử nào đang trong suốt không (để bỏ lượt vẽ thừa).
    pub ghosting: bool,
}

impl GpuScene {
    pub fn new(rs: &egui_wgpu::RenderState) -> Self {
        let device = &rs.device;
        let flags = rs.adapter.get_texture_format_features(COLOR_FORMAT).flags;
        let sample_count = if flags.sample_count_supported(4) { 4 } else { 1 };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ifc-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ifc-globals"),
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
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ifc-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32x3,
                2 => Unorm8x4,
                3 => Uint32
            ],
        };
        let make = |label: &str, fs: &str, transparent: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(vertex_layout.clone())],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend: transparent.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                // IFC không đảm bảo chiều quấn tam giác → vẽ cả hai mặt.
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(!transparent),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: sample_count, ..Default::default() },
                multiview_mask: None,
                cache: None,
            })
        };
        let opaque_pipeline = make("ifc-opaque", "fs_main", false);
        let transparent_pipeline = make("ifc-transparent", "fs_transparent", true);
        let ghost_pipeline = make("ifc-ghost", "fs_ghost", true);

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ifc-globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let state_tex = create_state_texture(device, 1);
        let bind_group = create_bind_group(device, &layout, &uniform, &state_tex);

        Self {
            opaque_pipeline,
            transparent_pipeline,
            ghost_pipeline,
            layout,
            bind_group,
            uniform,
            state_tex,
            model: None,
            targets: None,
            texture_id: None,
            sample_count,
            ghosting: false,
        }
    }

    /// Đưa geometry lên GPU (gọi một lần sau khi tải xong).
    pub fn upload(&mut self, rs: &egui_wgpu::RenderState, geom: &ModelGeometry, element_count: usize) {
        let device = &rs.device;
        let buf = |label: &str, contents: &[u8], usage| {
            // wgpu không cho buffer rỗng khi bind → luôn có ít nhất 4 byte.
            let contents = if contents.is_empty() { &[0u8; 4][..] } else { contents };
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage })
        };
        let vertices = buf("ifc-vertices", bytemuck::cast_slice(&geom.vertices), wgpu::BufferUsages::VERTEX);
        let opaque = buf("ifc-opaque", bytemuck::cast_slice(&geom.opaque_indices), wgpu::BufferUsages::INDEX);
        let transparent =
            buf("ifc-transparent", bytemuck::cast_slice(&geom.transparent_indices), wgpu::BufferUsages::INDEX);
        self.model = Some(ModelBuffers {
            vertices,
            opaque,
            opaque_count: geom.opaque_indices.len() as u32,
            transparent,
            transparent_count: geom.transparent_indices.len() as u32,
        });
        let rows = (element_count as u32 * 2).div_ceil(STATE_WIDTH).max(1);
        self.state_tex = create_state_texture(device, rows);
        self.bind_group = create_bind_group(device, &self.layout, &self.uniform, &self.state_tex);
    }

    pub fn clear_model(&mut self) {
        self.model = None;
    }

    /// Ghi trạng thái phần tử: 8 byte/phần tử (texel 1: R hiện, G đang chọn; texel 2: màu ghi đè
    /// RGB + A cờ ghi đè), độ dài bội số của `STATE_WIDTH*4`.
    pub fn write_state(&self, queue: &wgpu::Queue, rgba: &[u8]) {
        let size = self.state_tex.size();
        let needed = (size.width * size.height * 4) as usize;
        if rgba.len() < needed {
            return;
        }
        queue.write_texture(
            self.state_tex.as_image_copy(),
            &rgba[..needed],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.width * 4), rows_per_image: None },
            size,
        );
    }

    /// Vẽ một khung hình kích thước `size` (pixel), trả về texture để egui hiển thị.
    pub fn render(
        &mut self,
        rs: &egui_wgpu::RenderState,
        size: [u32; 2],
        globals: &Globals,
        background: [f64; 4],
    ) -> egui::TextureId {
        let size = [size[0].clamp(1, 8192), size[1].clamp(1, 8192)];
        self.ensure_targets(rs, size);
        let targets = self.targets.as_ref().expect("targets");
        rs.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(globals));

        let mut encoder = rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ifc-frame") });
        self.encode(&mut encoder, targets.msaa.as_ref(), &targets.resolve, &targets.depth, background);
        rs.queue.submit([encoder.finish()]);

        let mut renderer = rs.renderer.write();
        match self.texture_id {
            Some(id) => id,
            None => {
                let id = renderer.register_native_texture(&rs.device, &targets.resolve, wgpu::FilterMode::Linear);
                self.texture_id = Some(id);
                id
            }
        }
    }

    /// Ghi lệnh vẽ toàn bộ mô hình vào một bộ đích (màu [+ MSAA] + depth).
    fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        msaa: Option<&wgpu::TextureView>,
        resolve: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        background: [f64; 4],
    ) {
        let (view, resolve_target) = match msaa {
            Some(msaa) => (msaa, Some(resolve)),
            None => (resolve, None),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ifc-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: background[0],
                        g: background[1],
                        b: background[2],
                        a: background[3],
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some(m) = &self.model {
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, m.vertices.slice(..));
            if m.opaque_count > 0 {
                pass.set_pipeline(&self.opaque_pipeline);
                pass.set_index_buffer(m.opaque.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..m.opaque_count, 0, 0..1);
            }
            if m.transparent_count > 0 {
                pass.set_pipeline(&self.transparent_pipeline);
                pass.set_index_buffer(m.transparent.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..m.transparent_count, 0, 0..1);
            }
            // Phần tử đục đang được làm trong suốt (shader bỏ qua phần còn lại).
            if m.opaque_count > 0 && self.ghosting {
                pass.set_pipeline(&self.ghost_pipeline);
                pass.set_index_buffer(m.opaque.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..m.opaque_count, 0, 0..1);
            }
        }
    }

    /// Vẽ một ảnh thu nhỏ (cho thanh "view đã lưu") vào texture riêng, trả về texture egui mới.
    /// Gọi [`GpuScene::free_thumbnail`] khi không dùng nữa.
    pub fn render_thumbnail(
        &mut self,
        rs: &egui_wgpu::RenderState,
        size: [u32; 2],
        globals: &Globals,
        background: [f64; 4],
    ) -> egui::TextureId {
        let t = make_targets(&rs.device, [size[0].max(1), size[1].max(1)], self.sample_count);
        rs.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(globals));
        let mut encoder = rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ifc-thumb") });
        self.encode(&mut encoder, t.msaa.as_ref(), &t.resolve, &t.depth, background);
        rs.queue.submit([encoder.finish()]);
        rs.renderer.write().register_native_texture(&rs.device, &t.resolve, wgpu::FilterMode::Linear)
    }

    /// Vẽ một khung hình kích thước `size` rồi đọc điểm ảnh về CPU (cho ảnh đại diện dự án).
    pub fn capture(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2], globals: &Globals, background: [f64; 4]) -> Capture {
        let size = [size[0].max(1), size[1].max(1)];
        let t = make_targets(&rs.device, size, self.sample_count);
        rs.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(globals));
        let row = (size[0] * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buf = rs.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ifc-capture"),
            size: (row * size[1]) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ifc-capture") });
        self.encode(&mut encoder, t.msaa.as_ref(), &t.resolve, &t.depth, background);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &t.resolve_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(size[1]) },
            },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        rs.queue.submit([encoder.finish()]);
        let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = ready.clone();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            if r.is_ok() {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        });
        Capture { buf, size, row, ready }
    }

    pub fn free_thumbnail(rs: &egui_wgpu::RenderState, id: egui::TextureId) {
        rs.renderer.write().free_texture(&id);
    }

    fn ensure_targets(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let t = make_targets(&rs.device, size, self.sample_count);
        if let Some(id) = self.texture_id {
            rs.renderer.write().update_egui_texture_from_wgpu_texture(&rs.device, &t.resolve, wgpu::FilterMode::Linear, id);
        }
        self.targets = Some(t);
    }
}

fn make_targets(device: &wgpu::Device, size: [u32; 2], sample_count: u32) -> Targets {
    let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
    let tex = |label: &str, format, samples, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: extent,
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let resolve_tex = tex(
        "ifc-color",
        COLOR_FORMAT,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
    );
    let resolve = resolve_tex.create_view(&Default::default());
    let msaa = (sample_count > 1)
        .then(|| tex("ifc-msaa", COLOR_FORMAT, sample_count, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default()));
    let depth = tex("ifc-depth", DEPTH_FORMAT, sample_count, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
    Targets { size, msaa, resolve_tex, resolve, depth }
}

fn create_state_texture(device: &wgpu::Device, rows: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ifc-element-state"),
        size: wgpu::Extent3d { width: STATE_WIDTH, height: rows, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    state: &wgpu::Texture,
) -> wgpu::BindGroup {
    let view = state.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ifc-globals"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
        ],
    })
}
