//! Pipelines and the camera uniform.
use crate::instance::Instance;
use bytemuck::{Pod, Zeroable};

pub(crate) const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(crate) struct Globals {
    pub cam_cell: [i32; 2],
    pub cam_frac: [f32; 2],
    pub size: [f32; 2],
    pub target_size: [f32; 2],
    pub offset: [f32; 2],
    pub zoom: f32,
    pub scale: f32,
    pub flags: u32,
    pub grid_step: f32,
    pub grid_phase: [f32; 2],
    pub grid_color: [f32; 4],
}
pub(crate) const WHOLE_GRAY: u32 = 1;
pub(crate) const LINEAR_TARGET: u32 = 2;

pub(crate) struct Gpu {
    pub board: wgpu::RenderPipeline,
    pub mask: wgpu::RenderPipeline,
    pub external_layout: wgpu::BindGroupLayout,
    globals_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    buffer: wgpu::Buffer,
    /// Globals sets in the buffer, this far apart.
    stride: usize,
    bind: Option<wgpu::BindGroup>,
    pub linear_target: bool,
}

impl Gpu {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let texture = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("refdesk board"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(size_of::<Globals>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture(2, wgpu::TextureViewDimension::D2Array),
            ],
        });
        let external_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("refdesk picture"),
            entries: &[texture(0, wgpu::TextureViewDimension::D2)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("refdesk board"),
            bind_group_layouts: &[Some(&globals_layout), Some(&external_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Sint32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x2, 5 => Unorm8x4, 6 => Uint32
        ];
        let pipeline = |entry, format, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("refdesk board"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Instance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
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
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let max = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("refdesk pictures"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let stride = size_of::<Globals>()
            .next_multiple_of(device.limits().min_uniform_buffer_offset_alignment as usize);
        Self {
            board: pipeline(
                "fragment",
                format,
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            ),
            mask: pipeline(
                "mask",
                MASK_FORMAT,
                wgpu::BlendState {
                    color: max,
                    alpha: max,
                },
            ),
            external_layout,
            globals_layout,
            sampler,
            buffer: globals_buffer(device, stride),
            stride,
            bind: None,
            linear_target: format.is_srgb(),
        }
    }
    /// Upload the camera sets and rebind if the buffer or the atlas moved.
    pub fn set_globals(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sets: &[Globals],
        atlas: &wgpu::TextureView,
        atlas_changed: bool,
        bytes: &mut Vec<u8>,
    ) {
        bytes.clear();
        for set in sets {
            bytes.extend_from_slice(bytemuck::bytes_of(set));
            bytes.resize(bytes.len().next_multiple_of(self.stride), 0);
        }
        if bytes.len() as u64 > self.buffer.size() {
            self.buffer = globals_buffer(device, bytes.len().next_power_of_two());
            self.bind = None;
        }
        queue.write_buffer(&self.buffer, 0, bytes);
        if atlas_changed || self.bind.is_none() {
            self.bind = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("refdesk board"),
                layout: &self.globals_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.buffer,
                            offset: 0,
                            size: wgpu::BufferSize::new(size_of::<Globals>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(atlas),
                    },
                ],
            }));
        }
    }
    pub fn globals(&self) -> Option<&wgpu::BindGroup> {
        self.bind.as_ref()
    }
    pub fn offset(&self, set: usize) -> u32 {
        (set * self.stride) as u32
    }
}

fn globals_buffer(device: &wgpu::Device, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("refdesk camera"),
        size: size as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
