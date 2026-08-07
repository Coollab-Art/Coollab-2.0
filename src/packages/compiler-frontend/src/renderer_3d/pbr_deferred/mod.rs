use crate::bind_group_layouts::BindGroupLayouts;
use crate::glsl::{reflect_bind_group_layouts, reflect_ubo_layout};
use crate::renderer_3d::model_parsing::{MeshData, TextureInfo, TextureSource};
use crate::uniforms::connect_uniforms;
use crate::{DtnInitialColorAttachment, DtnInitialDepthStencilAttachment};
use compiler_backend::ir::{
    DataGraph, DataNode, DtnColorAttachment, DtnConstant, DtnDepthStencilAttachment,
    DtnFlatColorImage, DtnIndexBuffer, DtnLoadImage, DtnLoadImageFromMemory, DtnRenderPass,
    DtnRenderPipeline, DtnSampler, DtnShaderModule, DtnUniformBuffer, DtnVertexBuffer,
    DtnVertexBufferLayout, IntoOutputPin, OutputPin, OutputPins, UboField, UboLayout,
    default_depth_stencil_state,
};
use runtime::operations::prelude::{
    DataType, DtyBindGroup, DtyColorAttachment, DtyImage, DtyImageSize, DtyMat4, DtySampler,
    DtyVec3, MipmapMode, SamplerFilter, ShaderStage,
};
use runtime::operations::wgpu;
use utils::Result;
use values::prelude::{ColorValue, FloatValue, PathValue, UintValue, Vec4Value};

/// The G-buffer's three targets, in the order the fragment shader writes them.
const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const COMPOSITE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// What the pre-`DtnSampler` `TextureSampling::Trilinear` used for model
/// textures, kept so the sampling matches what the reference images were
/// rendered with.
const MODEL_TEXTURE_ANISOTROPY: u16 = 16;

const TRANSPARENT: ColorValue = ColorValue {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};

/// Deferred PBR: one G-buffer pass per mesh writing albedo / normal / composite
/// plus depth, then a single fullscreen lighting pass accumulating into the
/// composite target. Returns the lit image.
pub fn compile_renderer(
    meshes: &[MeshData],
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    view_proj: OutputPin<DtyMat4>,
    eye_pos: OutputPin<DtyVec3>,
) -> Result<OutputPin<DtyImage>> {
    if meshes.is_empty() {
        return Err("the model has no mesh to render".into());
    }

    let gbuffer = compile_gbuffer_passes(meshes, graph, render_size, view_proj, eye_pos)?;
    compile_lighting_pass(graph, render_size, &gbuffer)
}

fn compile_gbuffer_passes(
    meshes: &[MeshData],
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    view_proj: OutputPin<DtyMat4>,
    eye_pos: OutputPin<DtyVec3>,
) -> Result<OutputPins> {
    let vertex_shader_source = include_str!("./gbuffer_vertex.wgsl");
    let fragment_shader_source = include_str!("./gbuffer_fragment.wgsl");
    let parsed_vertex = naga::front::wgsl::parse_str(vertex_shader_source)
        .map_err(|error| format!("the G-buffer vertex shader does not compile: {error}"))?;
    let parsed_fragment = naga::front::wgsl::parse_str(fragment_shader_source)
        .map_err(|error| format!("the G-buffer fragment shader does not compile: {error}"))?;

    let mut layouts = BindGroupLayouts::add_to_graph(
        graph,
        reflect_bind_group_layouts(&[
            (&parsed_vertex, wgpu::ShaderStages::VERTEX),
            (&parsed_fragment, wgpu::ShaderStages::FRAGMENT),
        ])?,
        "GBuffer Material",
    );

    let vertex_shader = graph.add_node(DtnShaderModule::wgsl(
        vertex_shader_source,
        ShaderStage::Vertex,
    ));
    let fragment_shader = graph.add_node(DtnShaderModule::wgsl(
        fragment_shader_source,
        ShaderStage::Fragment,
    ));

    // One buffer per vertex attribute, each at the shader location its name maps to.
    let attribute_layouts: Vec<_> = VERTEX_ATTRIBUTES
        .iter()
        .enumerate()
        .map(|(shader_location, attribute)| {
            graph.add_node(vertex_buffer_layout(attribute, shader_location as u32))
        })
        .collect();

    let camera_uniform_buffer = {
        let mut uniform_buffer =
            DtnUniformBuffer::new(reflect_ubo_layout(&parsed_vertex, "Camera")?);
        uniform_buffer.label = Some("CameraUniforms".into());
        uniform_buffer.input_pin("view_proj")?.connect(view_proj)?;
        uniform_buffer.input_pin("eye_pos")?.connect(eye_pos)?;
        graph.add_node(uniform_buffer)
    };
    let camera_bind_group = layouts.build_bind_group(
        graph,
        1,
        Some("Camera".into()),
        vec![("camera".to_owned(), camera_uniform_buffer.into_output_pin())],
    )?;

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.label = Some("GBuffer".into());
        pipeline.color_targets = vec![
            ALBEDO_FORMAT.into(),
            NORMAL_FORMAT.into(),
            COMPOSITE_FORMAT.into(),
        ];
        pipeline.primitive = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            polygon_mode: wgpu::PolygonMode::Fill,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        };
        pipeline.depth_stencil_state = Some(wgpu::DepthStencilState {
            depth_write_enabled: Some(true),
            ..default_depth_stencil_state(DEPTH_FORMAT)
        });
        pipeline.vertex_shader.connect(vertex_shader);
        pipeline.fragment_shader.connect(fragment_shader);
        for layout in attribute_layouts {
            pipeline.add_vertex_buffer_layout(layout);
        }
        layouts.connect_to_pipeline(&mut pipeline);
        graph.add_node(pipeline)
    };

    let mut previous_pass: Option<OutputPins> = None;
    for (i, mesh) in meshes.iter().enumerate() {
        let mut pass = DtnRenderPass::new();
        pass.label = Some(format!("GBuffer {i}"));
        pass.render_size.connect(render_size);
        pass.pipeline.connect(pipeline);

        match &previous_pass {
            // Subsequent passes load the previous pass's targets.
            Some(previous) => {
                for target in ["albedo", "normal", "composite"] {
                    let mut color = DtnColorAttachment::new();
                    color.image.connect(previous.output_pin_named(target)?)?;
                    pass.add_color_attachment(target, graph.add_node(color));
                }
                let mut depth = DtnDepthStencilAttachment::new();
                depth.depth.connect(previous.output_pin_named("depth")?)?;
                pass.set_depth_stencil_attachment(graph.add_node(depth));
            }
            // The first pass clears them.
            None => {
                for (target, format) in [
                    ("albedo", ALBEDO_FORMAT),
                    ("normal", NORMAL_FORMAT),
                    ("composite", COMPOSITE_FORMAT),
                ] {
                    pass.add_color_attachment(
                        target,
                        initial_color_attachment(graph, render_size, format, TRANSPARENT),
                    );
                }
                let mut depth = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
                depth.size.connect(render_size);
                pass.set_depth_stencil_attachment(graph.add_node(depth));
            }
        }

        pass.add_bind_group(material_bind_group(graph, &mut layouts, mesh, render_size)?);
        pass.add_bind_group(camera_bind_group);

        for attribute in VERTEX_ATTRIBUTES {
            let mut buffer = DtnVertexBuffer::new();
            buffer.label = Some(attribute.name.to_owned());
            buffer.data = (attribute.data)(mesh);
            pass.add_vertex_buffer(graph.add_node(buffer));
        }
        if let Some(indices) = &mesh.indices {
            let mut index_buffer = DtnIndexBuffer::new();
            index_buffer.data = indices.clone();
            pass.set_index_buffer(graph.add_node(index_buffer));
        }
        pass.vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(mesh.element_count))));

        previous_pass = Some(graph.add_node(pass));
    }

    layouts.verify_all_bind_groups_created()?;
    // The loop ran at least once: `meshes` was checked non-empty by the caller.
    previous_pass.ok_or_else(|| "no G-buffer pass was built".into())
}

/// A bufferless fullscreen pass reading the G-buffer and accumulating light into
/// its composite target (additive blend), so it loads that image rather than
/// clearing a fresh one - which is why this doesn't use `DtnFullscreenPass`.
fn compile_lighting_pass(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    gbuffer: &OutputPins,
) -> Result<OutputPin<DtyImage>> {
    let vertex_shader_source = include_str!("./light_vertex.wgsl");
    let fragment_shader_source = include_str!("./light_fragment.wgsl");
    let parsed_vertex = naga::front::wgsl::parse_str(vertex_shader_source)
        .map_err(|error| format!("the lighting vertex shader does not compile: {error}"))?;
    let parsed_fragment = naga::front::wgsl::parse_str(fragment_shader_source)
        .map_err(|error| format!("the lighting fragment shader does not compile: {error}"))?;

    let mut layouts = BindGroupLayouts::add_to_graph(
        graph,
        reflect_bind_group_layouts(&[
            (&parsed_vertex, wgpu::ShaderStages::VERTEX),
            (&parsed_fragment, wgpu::ShaderStages::FRAGMENT),
        ])?,
        "Lighting",
    );

    let vertex_shader = graph.add_node(DtnShaderModule::wgsl(
        vertex_shader_source,
        ShaderStage::Vertex,
    ));
    let fragment_shader = graph.add_node(DtnShaderModule::wgsl(
        fragment_shader_source,
        ShaderStage::Fragment,
    ));

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.label = Some("Lighting".into());
        pipeline.color_targets = vec![wgpu::ColorTargetState {
            format: COMPOSITE_FORMAT,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::REPLACE,
            }),
            write_mask: wgpu::ColorWrites::ALL,
        }];
        pipeline.vertex_shader.connect(vertex_shader);
        pipeline.fragment_shader.connect(fragment_shader);
        layouts.connect_to_pipeline(&mut pipeline);
        graph.add_node(pipeline)
    };

    let bind_group = layouts.build_bind_group(
        graph,
        0,
        Some("Lighting".into()),
        vec![
            (
                "t_albedo".to_owned(),
                gbuffer.output_pin_named("albedo")?.into_output_pin(),
            ),
            (
                "t_normal".to_owned(),
                gbuffer.output_pin_named("normal")?.into_output_pin(),
            ),
        ],
    )?;
    layouts.verify_all_bind_groups_created()?;

    let mut pass = DtnRenderPass::new();
    pass.label = Some("Lighting".into());
    pass.render_size.connect(render_size);
    pass.pipeline.connect(pipeline);
    pass.add_bind_group(bind_group);

    let mut composite = DtnColorAttachment::new();
    composite
        .image
        .connect(gbuffer.output_pin_named("composite")?)?;
    pass.add_color_attachment("out", graph.add_node(composite));
    // Bufferless: three vertices, no vertex or index buffer.
    pass.vertex_end
        .connect(graph.add_node(DtnConstant::new(UintValue(3))));

    graph
        .add_node(pass)
        .output_pin_named("out")?
        .try_typed::<DtyImage>()
}

/// A vertex attribute the G-buffer shaders declare, in shader-location order.
/// `data` falls back to zeros for the attributes a model may omit, so every mesh
/// feeds the same buffer set the pipeline's layouts expect.
struct VertexAttribute {
    name: &'static str,
    components: usize,
    data: fn(&MeshData) -> Vec<f32>,
}

const VERTEX_ATTRIBUTES: &[VertexAttribute] = &[
    VertexAttribute {
        name: "Position",
        components: 3,
        data: |mesh| mesh.positions.clone(),
    },
    VertexAttribute {
        name: "Normal",
        components: 3,
        data: |mesh| mesh.normals.clone(),
    },
    VertexAttribute {
        name: "UV",
        components: 2,
        data: |mesh| zeros_if_absent(&mesh.uvs, mesh.vertex_count, 2),
    },
    VertexAttribute {
        name: "Tangent",
        components: 3,
        data: |mesh| zeros_if_absent(&mesh.tangents, mesh.vertex_count, 3),
    },
    VertexAttribute {
        name: "Bitangent",
        components: 3,
        data: |mesh| zeros_if_absent(&mesh.bitangents, mesh.vertex_count, 3),
    },
];

fn zeros_if_absent(data: &Option<Vec<f32>>, vertex_count: u32, components: usize) -> Vec<f32> {
    data.clone()
        .unwrap_or_else(|| vec![0.0; vertex_count as usize * components])
}

fn vertex_buffer_layout(
    attribute: &VertexAttribute,
    shader_location: u32,
) -> DtnVertexBufferLayout {
    let mut layout = DtnVertexBufferLayout::new(
        (attribute.components * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            offset: 0,
            shader_location,
            format: match attribute.components {
                2 => wgpu::VertexFormat::Float32x2,
                _ => wgpu::VertexFormat::Float32x3,
            },
        }],
    );
    layout.label = Some(attribute.name.to_owned());
    layout
}

/// The material UBO's layout, hardcoded rather than reflected because the
/// G-buffer fragment declares it behind a texture-heavy group whose reflection
/// we only use for the bindings.
// TODO(Compiler) reflect this from the shader like every other UBO, so the two
// can't drift apart.
fn material_ubo_layout() -> UboLayout {
    UboLayout {
        size: 48,
        fields: vec![
            UboField {
                name: "base_color".into(),
                offset: 0,
                data_type: DataType::Vec4,
            },
            UboField {
                name: "emissive".into(),
                offset: 16,
                data_type: DataType::Vec4,
            },
            UboField {
                name: "metallic".into(),
                offset: 32,
                data_type: DataType::Float,
            },
            UboField {
                name: "roughness".into(),
                offset: 36,
                data_type: DataType::Float,
            },
        ],
    }
}

/// The per-mesh material group: its uniform block, plus a texture + sampler pair
/// per PBR map (a flat fallback image where the model has no map).
fn material_bind_group(
    graph: &mut DataGraph,
    layouts: &mut BindGroupLayouts,
    mesh: &MeshData,
    render_size: OutputPin<DtyImageSize>,
) -> Result<OutputPin<DtyBindGroup>> {
    let material = &mesh.material;

    let uniform_buffer = {
        let mut uniform_buffer = DtnUniformBuffer::new(material_ubo_layout());
        // The shader declares both as vec4, and `connect_uniforms` wants a
        // producer of the field's own type - a Color would need an explicit
        // convert node in between.
        let base_color = graph
            .add_node(DtnConstant::new(Vec4Value(glam::Vec4::from_array(
                material.base_color,
            ))))
            .into_output_pin();
        let emissive = graph
            .add_node(DtnConstant::new(Vec4Value(glam::Vec4::new(
                material.emissive[0],
                material.emissive[1],
                material.emissive[2],
                1.0,
            ))))
            .into_output_pin();
        let metallic = graph
            .add_node(DtnConstant::new(FloatValue(material.metallic)))
            .into_output_pin();
        let roughness = graph
            .add_node(DtnConstant::new(FloatValue(material.roughness)))
            .into_output_pin();
        connect_uniforms(
            &mut uniform_buffer,
            vec![
                ("base_color".into(), base_color),
                ("emissive".into(), emissive),
                ("metallic".into(), metallic),
                ("roughness".into(), roughness),
            ],
        )?;
        graph.add_node(uniform_buffer)
    };

    let mut entries = vec![("material".to_owned(), uniform_buffer.into_output_pin())];
    const WHITE: ColorValue = ColorValue {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    // A flat normal map points straight out of the surface: (0, 0, 1) encoded.
    const FLAT_NORMAL: ColorValue = ColorValue {
        r: 0.5,
        g: 0.5,
        b: 1.0,
        a: 1.0,
    };
    for (name, texture, fallback) in [
        ("base_color", &material.base_color_texture, WHITE),
        (
            "metallic_roughness",
            &material.metallic_roughness_texture,
            WHITE,
        ),
        ("normal", &material.normal_texture, FLAT_NORMAL),
        ("emissive", &material.emissive_texture, WHITE),
    ] {
        let (image, sampler) = match texture {
            Some(texture) => (
                texture_image(graph, texture),
                // A model texture is minified across a whole mesh, so it wants
                // the mip chain and anisotropy at grazing angles.
                sampler(
                    graph,
                    texture.magnification,
                    texture.mipmap_mode,
                    MODEL_TEXTURE_ANISOTROPY,
                ),
            ),
            None => (
                flat_fallback_image(graph, render_size, fallback),
                // A flat fallback is one colour - filtering it is pointless.
                sampler(graph, SamplerFilter::Nearest, MipmapMode::Off, 1),
            ),
        };
        entries.push((format!("t_{name}"), image.into_output_pin()));
        entries.push((format!("s_{name}"), sampler.into_output_pin()));
    }

    layouts.build_bind_group(graph, 0, Some("GBuffer".into()), entries)
}

fn texture_image(graph: &mut DataGraph, texture: &TextureInfo) -> OutputPin<DtyImage> {
    match &texture.source {
        TextureSource::File(path) => {
            let mut load = DtnLoadImage::new();
            load.path
                .connect(graph.add_node(DtnConstant::new(PathValue::new(path))));
            graph.add_node(load)
        }
        TextureSource::InMemory(bytes) => {
            let mut load = DtnLoadImageFromMemory::new();
            load.data = bytes.clone();
            graph.add_node(load)
        }
    }
}

fn flat_fallback_image(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    color: ColorValue,
) -> OutputPin<DtyImage> {
    let mut flat = DtnFlatColorImage::new();
    flat.color.connect(graph.add_node(DtnConstant::new(color)));
    flat.size.connect(render_size);
    graph.add_node(flat)
}

fn sampler(
    graph: &mut DataGraph,
    filter: SamplerFilter,
    mipmap_mode: MipmapMode,
    anisotropy: u16,
) -> OutputPin<DtySampler> {
    let mut sampler = DtnSampler::new();
    let filter = graph.add_node(DtnConstant::new(filter));
    sampler.magnification.connect(filter);
    sampler.minification.connect(filter);
    sampler
        .mipmap_mode
        .connect(graph.add_node(DtnConstant::new(mipmap_mode)));
    sampler.anisotropy = anisotropy;
    graph.add_node(sampler)
}

fn initial_color_attachment(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    format: wgpu::TextureFormat,
    clear_color: ColorValue,
) -> OutputPin<DtyColorAttachment> {
    let mut attachment = DtnInitialColorAttachment::new(format);
    attachment.size.connect(render_size);
    attachment
        .clear_color
        .connect(graph.add_node(DtnConstant::new(clear_color)));
    graph.add_node(attachment)
}
