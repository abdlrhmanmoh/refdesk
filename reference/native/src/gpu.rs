//! Image passes share the window's wgpu render pass. Flush at ink or text
//! boundaries so an image above a note really does cover the note.
use eframe::{
    egui, egui_wgpu,
    wgpu::{self, util::DeviceExt},
};
use refdesk_core::Rect;

pub struct Canvas {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
}

impl Canvas {
    pub fn new(rs: &egui_wgpu::RenderState) -> Self {
        let device = &rs.device;
        let shader = device.create_shader_module(wgpu::include_wgsl!("image.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Refdesk images"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 20,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: rs.target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let format = if rs.target_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        Self {
            layout: pipeline.get_bind_group_layout(0),
            pipeline,
            sampler,
            format,
        }
    }

    pub fn upload(
        &self,
        rs: &egui_wgpu::RenderState,
        size: [u32; 2],
        pixels: &[u8],
    ) -> wgpu::BindGroup {
        let texture = rs.device.create_texture_with_data(
            &rs.queue,
            &wgpu::TextureDescriptor {
                label: Some("Refdesk preview"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            pixels,
        );
        let view = texture.create_view(&Default::default());
        rs.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Refdesk preview"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }
}

/// Destination corner to source coordinates: undo mirror, undo CW rotation,
/// then restrict sampling to the original-file crop.
fn uv(mut x: f32, mut y: f32, turns: u8, mirror: bool, crop: Option<Rect>) -> [f32; 2] {
    if mirror {
        x = 1. - x;
    }
    for _ in 0..turns % 4 {
        (x, y) = (y, 1. - x);
    }
    let [left, top, w, h] = crop.unwrap_or([0., 0., 1., 1.]);
    [left as f32 + w as f32 * x, top as f32 + h as f32 * y]
}

#[derive(Default)]
pub struct Batch {
    vertices: Vec<[f32; 5]>,
    images: Vec<wgpu::BindGroup>,
}
impl Batch {
    pub fn push(
        &mut self,
        painter: &egui::Painter,
        rect: egui::Rect,
        texture: &wgpu::BindGroup,
        turns: u8,
        mirror: bool,
        crop: Option<Rect>,
    ) {
        let viewport = painter.clip_rect();
        for [x, y] in [[0., 0.], [1., 0.], [0., 1.], [1., 1.]] {
            let [u, v] = uv(x, y, turns, mirror, crop);
            let p = (rect.min - viewport.min + rect.size() * egui::vec2(x, y)) / viewport.size();
            self.vertices
                .push([2. * p.x - 1., 1. - 2. * p.y, u, v, painter.opacity()]);
        }
        self.images.push(texture.clone());
    }
    pub fn flush(&mut self, painter: &egui::Painter, canvas: &Canvas, device: &wgpu::Device) {
        if self.images.is_empty() {
            return;
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Refdesk image quads"),
            contents: bytemuck::cast_slice(&self.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        self.vertices.clear();
        let pass = Images {
            pipeline: canvas.pipeline.clone(),
            buffer,
            images: std::mem::take(&mut self.images),
        };
        painter.add(egui_wgpu::Callback::new_paint_callback(
            painter.clip_rect(),
            pass,
        ));
    }
}
struct Images {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    images: Vec<wgpu::BindGroup>,
}
impl egui_wgpu::CallbackTrait for Images {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        for (n, group) in self.images.iter().enumerate() {
            pass.set_bind_group(0, group, &[]);
            let start = n as u32 * 4;
            pass.draw(start..start + 4, 0..1);
        }
    }
}

#[test]
fn crop_precedes_rotation_and_mirror() {
    let crop = Some([0.25, 0.125, 0.5, 0.25]);
    assert_eq!(uv(0., 0., 1, false, crop), [0.25, 0.375]);
    assert_eq!(uv(0., 0., 1, true, crop), [0.25, 0.125]);
    assert_eq!(uv(1., 0., 3, true, crop), [0.75, 0.125]);
    assert_eq!(uv(1., 0., 4, false, None), [1., 0.]);
}
