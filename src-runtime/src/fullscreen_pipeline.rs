use std::borrow::Cow;
use wgpu::util::DeviceExt;

pub struct FullscreenPipeline {
    pipeline: wgpu::RenderPipeline,
    bind_groups: Vec<wgpu::BindGroup>,
    pub bind_group_datas: Vec<BindGroupData>, // TODO the buffer should not be part of the pipeline (and / or rename this class FullscreenPass)
                                              // TODO share uniform buffers between passes? For example most of them need Time, Render Size, etc.
}

pub enum BindGroupData {
    UniformBuffer {
        buffer: wgpu::Buffer,
        sources: Vec<runtime_graph::Uniform>,
    },
    Image {}, // TODO
}

impl FullscreenPipeline {
    pub fn new(
        device: &wgpu::Device,
        texture_format: &wgpu::TextureFormat,
        desc: &runtime_graph::FullscreenPipeline, // TODO rename type as FullscreenPipelineDesc to avoid confusion bu having 2 types with the same name in different modules
    ) -> Option<Self> {
        let frag_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: desc.fragment_source.clone(),
        });

        let vert_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(
                // TODO use include_bytes instead of coding the shader here
                r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(
    @builtin(vertex_index) in_vertex_index: u32,
) -> VertexOutput {
    // We use a trick explained here https://stackoverflow.com/a/59739538
    // to draw fullscreen with a single triangle.
    // This is supposed to be more efficient than two triangles

    var out: VertexOutput;
    const positions = array<vec2f, 3>(vec2f(-1., -1.), vec2f(3., -1.), vec2f(-1., 3.));
    let position = positions[in_vertex_index];
    out.clip_position = vec4<f32>(position, 0.0, 1.0);
    out.uv = 0.5 * position + vec2f(0.5);
    return out;
}
            "#,
            )),
        });

        let mut bind_group_layouts = Vec::<wgpu::BindGroupLayout>::new();
        let mut bind_group_datas = Vec::<BindGroupData>::new();
        let mut bind_groups = Vec::<wgpu::BindGroup>::new();

        for bind_group_desc in &desc.bind_groups {
            match &bind_group_desc.content {
                runtime_graph::BindGroupContent::UniformBuffer { size, uniforms } => {
                    let bind_group_layout =
                        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                            entries: &[wgpu::BindGroupLayoutEntry {
                                binding: 0,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Buffer {
                                    ty: wgpu::BufferBindingType::Uniform,
                                    has_dynamic_offset: false,
                                    min_binding_size: None,
                                },
                                count: None,
                            }],
                            label: Some("ubo_bind_group_layout"), // TODO
                        });

                    // TODO only init buffer size, no need to upload data right now
                    let buffer_data = vec![0u8; *size as usize];
                    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("UBO Buffer"), // TODO
                        contents: &buffer_data,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    });

                    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        layout: &bind_group_layout,
                        entries: &[wgpu::BindGroupEntry {
                            binding: 0,
                            resource: buffer.as_entire_binding(),
                        }],
                        label: Some("ubo_bind_group"), // TODO
                    });

                    bind_group_layouts.push(bind_group_layout);
                    bind_group_datas.push(BindGroupData::UniformBuffer {
                        buffer,
                        sources: uniforms.clone(),
                    });
                    bind_groups.push(bind_group);
                }
                runtime_graph::BindGroupContent::Image { path } => {
                    // TODO
                }
            }
        }

        let bind_group_layouts_refs = bind_group_layouts
            .iter()
            .collect::<Vec<&wgpu::BindGroupLayout>>(); // TODO can maybe be improved? 

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &bind_group_layouts_refs,
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, // TODO add Label param, and reuse it as the frag and vert label (with suffix)
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vert_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &frag_shader,
                entry_point: desc.entry_point,
                targets: &[Some((*texture_format).into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        Some(FullscreenPipeline {
            pipeline,
            bind_groups,
            bind_group_datas,
        })
    }

    pub fn render(&self, render_pass: &mut wgpu::RenderPass) {
        render_pass.set_pipeline(&self.pipeline);
        let mut index = 0; // TODO should we assume that bing group index match the order of the Vec? In that case remove the bind_group_index from the RuntimeGraph descriptor
        for bind_group in &self.bind_groups {
            render_pass.set_bind_group(index, bind_group, &[]);
            index += 1;
        }
        render_pass.draw(0..3, 0..1);
    }
}
