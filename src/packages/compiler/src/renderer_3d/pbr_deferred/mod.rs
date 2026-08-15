use crate::data_graph::{DataNode, TypedDataNode};
use crate::gpu_helpers::{
    DtnAllInOneFullscreenPass, DtnAllInOneMeshPass, DtnInitialColorAttachment,
    DtnInitialDepthStencilAttachment,
};
use crate::ir::{
    DtnColorAttachment, DtnConstant, DtnDecodeImage, DtnDepthStencilAttachment, DtnEmbeddedFile,
    DtnFlatColorImage, DtnLoadFile, DtnSampler, IrGraph, default_depth_stencil_state,
};
use crate::pin::{
    InputPin, IntoOutputPin, OutputPin, OutputPinSpec, OutputPins, TypedAtConstruction,
};
use crate::renderer_3d::model_parsing::{
    LightData, MeshData, ModelData, TextureInfo, TextureSource,
};
use runtime::operations::prelude::{
    DataType, DtyImage, DtyImageSize, DtyMat4, DtySampler, DtyVec3, MipmapMode, SamplerAddressMode,
    SamplerFilter,
};
use runtime::operations::wgpu;
use utils::Result;
use values::prelude::{ColorValue, FloatValue, PathValue, UintValue, Vec4Value};

/// The G-buffer's three targets.
const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const COMPOSITE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const WORLD_POSITION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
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

/// Deferred PBR: one G-buffer `DtnAllInOneMeshPass` per mesh writing albedo / normal
/// / composite plus depth, then a single `DtnAllInOneFullscreenPass` accumulating light
/// into the composite target. Outputs the lit image.
#[derive(Debug, Clone, DataNode)]
pub struct DtnPbrDeferredRenderer {
    pub label: Option<String>,
    pub render_size: InputPin<DtyImageSize>,
    pub view_proj: InputPin<DtyMat4>,
    pub eye_pos: InputPin<DtyVec3>,
    model_data: ModelData,
}

impl DtnPbrDeferredRenderer {
    pub fn new(model_data: ModelData) -> Self {
        Self {
            model_data,
            ..Self::default()
        }
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::Image)]
    }
}

impl TypedDataNode for DtnPbrDeferredRenderer {
    type Outputs = Result<OutputPin<DtyImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let render_size = self
            .render_size
            .producer()
            .ok_or("the 'render_size' pin is unplugged")?;
        let view_proj = self
            .view_proj
            .producer()
            .ok_or("the 'view_proj' pin is unplugged")?;
        let eye_pos = self
            .eye_pos
            .producer()
            .ok_or("the 'eye_pos' pin is unplugged")?;

        let mut opaque_meshes = Vec::new();
        let mut transparent_meshes = Vec::new();
        for (i, mesh) in self.model_data.meshes.iter().enumerate() {
            if mesh.material.is_transparent {
                transparent_meshes.push((i, mesh));
            } else {
                opaque_meshes.push((i, mesh));
            }
        }

        let mut pass_template = DtnAllInOneMeshPass::new(
            include_str!("./gbuffer_vertex.wgsl"),
            include_str!("./gbuffer_fragment.wgsl"),
        )?;
        pass_template.primitive_state = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            polygon_mode: wgpu::PolygonMode::Fill,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        };
        pass_template.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
        pass_template.render_size.connect(render_size);
        pass_template.input_pin("view_proj")?.connect(view_proj)?;
        pass_template.input_pin("eye_pos")?.connect(eye_pos)?;

        let mut previous_pass: Option<OutputPins> = None;
        for (i, mesh) in opaque_meshes {
            let mut pass = pass_template.clone();
            pass.label = Some(format!("GBuffer {i}"));

            let material = &mesh.material;
            if material.double_sided {
                pass.primitive_state.cull_mode = None;
            }

            match &previous_pass {
                // Subsequent passes load the previous pass's targets.
                Some(previous) => {
                    for (target, format) in TARGETS {
                        let attachment = {
                            let mut color = DtnColorAttachment::new();
                            color.image.connect(previous.output_pin_named(target)?)?;
                            graph.add_node(color)
                        };
                        pass.add_color_target(target, format.into(), attachment)?;
                    }
                    let depth_attachment = {
                        let mut depth = DtnDepthStencilAttachment::new();
                        depth.depth.connect(previous.output_pin_named("depth")?)?;
                        graph.add_node(depth)
                    };
                    pass.set_depth_stencil_attachment(depth_attachment);
                }
                // The first pass clears them.
                None => {
                    for (target, format) in TARGETS {
                        let attachment = {
                            let mut attachment = DtnInitialColorAttachment::new(format);
                            attachment.size.connect(render_size);
                            attachment
                                .clear_color
                                .connect(graph.add_node(DtnConstant::new(TRANSPARENT)));
                            graph.add_node(attachment)?
                        };
                        pass.add_color_target(target, format.into(), attachment)?;
                    }
                    let depth_attachment = {
                        let mut depth = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
                        depth.size.connect(render_size);
                        graph.add_node(depth)?
                    };
                    pass.set_depth_stencil_attachment(depth_attachment);
                }
            }

            connect_material(graph, &mut pass, mesh, render_size)?;

            let vertex_count = mesh.vertex_count();
            pass.add_vertex_buffer(
                &["position"],
                wgpu::VertexStepMode::Vertex,
                mesh.positions.clone(),
            )?;
            pass.add_vertex_buffer(
                &["normal"],
                wgpu::VertexStepMode::Vertex,
                mesh.normals.clone(),
            )?;
            for (attribute, data, components) in [
                ("uv", mesh.uvs.clone(), 2),
                ("tangent", mesh.tangents.clone(), 3),
                ("bitangent", mesh.bitangents.clone(), 3),
            ] {
                let data = data.unwrap_or_else(|| vec![0.0; vertex_count * components]);
                pass.add_vertex_buffer(&[attribute], wgpu::VertexStepMode::Vertex, data)?;
            }
            pass.indices = mesh.indices.clone();

            previous_pass = Some(graph.add_node(pass)?);
        }

        let gbuffer = previous_pass.ok_or("the model has no opaque meshes to render")?;
        let mut current_image = lighting_pass(
            graph,
            render_size,
            &gbuffer,
            eye_pos,
            &self.model_data.lights,
        )?
        .into_output_pin();
        let depth_buffer = gbuffer.output_pin_named("depth")?;

        if !transparent_meshes.is_empty() {
            let (light_bindings, light_evaluations) =
                generate_light_bindings(self.model_data.lights.len());
            let pbr_funcs = include_str!("./pbr_functions.wgsl");
            let forward_frag_template = include_str!("./forward_fragment.wgsl");
            let forward_frag = forward_frag_template
                .replace("// {LIGHT_BINDINGS}", &light_bindings)
                .replace("// {LIGHT_EVALUATION}", &light_evaluations);
            let combined_frag = format!("{}\n{}", pbr_funcs, forward_frag);

            let mut forward_template =
                DtnAllInOneMeshPass::new(include_str!("./gbuffer_vertex.wgsl"), &combined_frag)?;
            forward_template.primitive_state = wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                polygon_mode: wgpu::PolygonMode::Fill,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            };

            // Read depth but don't write
            let mut depth_state = default_depth_stencil_state(DEPTH_FORMAT);
            depth_state.depth_write_enabled = Some(false);
            forward_template.depth_stencil_state = Some(depth_state);
            forward_template.render_size.connect(render_size);
            forward_template
                .input_pin("view_proj")?
                .connect(view_proj)?;
            forward_template.input_pin("eye_pos")?.connect(eye_pos)?;

            for (i, mesh) in transparent_meshes {
                let mut pass = forward_template.clone();
                pass.label = Some(format!("Forward Transparent {i}"));

                let material = &mesh.material;
                if material.double_sided {
                    pass.primitive_state.cull_mode = None;
                }

                // Blend on top of the current composite image
                let attachment = {
                    let mut color = DtnColorAttachment::new();
                    color.image.connect(current_image)?;
                    graph.add_node(color)
                };

                let mut color_state = wgpu::ColorTargetState::from(COMPOSITE_FORMAT);
                color_state.blend = Some(wgpu::BlendState::ALPHA_BLENDING);
                pass.add_color_target("composite", color_state, attachment)?;

                let depth_attachment = {
                    let mut d = DtnDepthStencilAttachment::new();
                    d.depth.connect(depth_buffer.clone())?;
                    graph.add_node(d)
                };
                pass.set_depth_stencil_attachment(depth_attachment);

                connect_material(graph, &mut pass, mesh, render_size)?;

                // Bind dynamic lights for forward pass
                for (li, l) in self.model_data.lights.iter().enumerate() {
                    let type_val = UintValue(l.light_type);
                    let pos_val = Vec4Value(glam::Vec4::new(
                        l.position[0],
                        l.position[1],
                        l.position[2],
                        0.0,
                    ));
                    let dir_val = Vec4Value(glam::Vec4::new(
                        l.direction[0],
                        l.direction[1],
                        l.direction[2],
                        0.0,
                    ));
                    let color_val =
                        Vec4Value(glam::Vec4::new(l.color[0], l.color[1], l.color[2], 0.0));
                    let range_val = FloatValue(l.range);
                    let angles_val = Vec4Value(glam::Vec4::new(
                        l.inner_cone_angle,
                        l.outer_cone_angle,
                        0.0,
                        0.0,
                    ));

                    pass.input_pin(&format!("light_type_{li}"))?
                        .connect(graph.add_node(DtnConstant::new(type_val)))?;
                    pass.input_pin(&format!("light_pos_{li}"))?
                        .connect(graph.add_node(DtnConstant::new(pos_val)))?;
                    pass.input_pin(&format!("light_dir_{li}"))?
                        .connect(graph.add_node(DtnConstant::new(dir_val)))?;
                    pass.input_pin(&format!("light_color_{li}"))?
                        .connect(graph.add_node(DtnConstant::new(color_val)))?;
                    pass.input_pin(&format!("light_range_{li}"))?
                        .connect(graph.add_node(DtnConstant::new(range_val)))?;
                    pass.input_pin(&format!("light_angles_{li}"))?
                        .connect(graph.add_node(DtnConstant::new(angles_val)))?;
                }

                let vertex_count = mesh.vertex_count();
                pass.add_vertex_buffer(
                    &["position"],
                    wgpu::VertexStepMode::Vertex,
                    mesh.positions.clone(),
                )?;
                pass.add_vertex_buffer(
                    &["normal"],
                    wgpu::VertexStepMode::Vertex,
                    mesh.normals.clone(),
                )?;
                for (attribute, data, components) in [
                    ("uv", mesh.uvs.clone(), 2),
                    ("tangent", mesh.tangents.clone(), 3),
                    ("bitangent", mesh.bitangents.clone(), 3),
                ] {
                    let data = data.unwrap_or_else(|| vec![0.0; vertex_count * components]);
                    pass.add_vertex_buffer(&[attribute], wgpu::VertexStepMode::Vertex, data)?;
                }
                pass.indices = mesh.indices.clone();

                let executed_pass = graph.add_node(pass)?;
                current_image = executed_pass.output_pin_named("composite")?;
            }
        }

        tonemapping_pass(graph, render_size, current_image)
    }
}

/// The G-buffer's color targets.
const TARGETS: [(&str, wgpu::TextureFormat); 4] = [
    ("albedo_metallic", ALBEDO_FORMAT),
    ("normal_roughness", NORMAL_FORMAT),
    ("composite", COMPOSITE_FORMAT),
    ("world_position", WORLD_POSITION_FORMAT),
];

/// A bufferless fullscreen pass reading the G-buffer and accumulating light into
/// its composite target, so it blends additively into that image rather than
/// clearing a fresh one.

fn generate_light_bindings(active_light_count: usize) -> (String, String) {
    let mut light_fields = String::new();
    let mut light_evaluations = String::new();

    for i in 0..active_light_count {
        light_fields.push_str(&format!(
            "    light_type_{i}: u32,\n    light_pos_{i}: vec4<f32>,\n    light_dir_{i}: vec4<f32>,\n    light_color_{i}: vec4<f32>,\n    light_range_{i}: f32,\n    light_angles_{i}: vec4<f32>,\n"
        ));

        light_evaluations.push_str(&format!(
            r#"
        if (lights.light_type_{i} != 0u) {{
            Lo += evaluate_punctual_light(
                lights.light_type_{i}, 
                lights.light_pos_{i}.xyz, 
                lights.light_dir_{i}.xyz, 
                lights.light_color_{i}.xyz, 
                lights.light_range_{i}, 
                lights.light_angles_{i}.xy, 
                world_pos, 
                n, V, albedo, metallic, roughness, F0
            );
        }}
"#
        ));
    }

    let light_bindings = if active_light_count > 0 {
        format!(
            "struct Lights {{\n{light_fields}}};\n@group(0) @binding(4) var<uniform> lights: Lights;"
        )
    } else {
        String::new()
    };

    (light_bindings, light_evaluations)
}

fn tonemapping_pass(
    graph: &mut IrGraph,
    render_size: OutputPin<DtyImageSize>,
    linear_image: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<DtyImage>> {
    let mut pass =
        DtnAllInOneFullscreenPass::new(include_str!("./tonemap_fragment.wgsl"), COMPOSITE_FORMAT)?;
    pass.label = Some("Tonemapping".into());
    pass.render_size.connect(render_size);
    pass.input_pin("t_linear")?.connect(linear_image)?;

    let composite = {
        let mut initial = DtnInitialColorAttachment::new(COMPOSITE_FORMAT);
        initial.size.connect(render_size);
        initial
            .clear_color
            .connect(graph.add_node(DtnConstant::new(TRANSPARENT)));
        graph.add_node(initial)?
    };
    pass.color_attachment.connect(composite);

    Ok(graph.add_node(pass)?)
}

fn lighting_pass(
    graph: &mut IrGraph,
    render_size: OutputPin<DtyImageSize>,
    gbuffer: &OutputPins,
    eye_pos: OutputPin<DtyVec3>,
    lights: &[LightData],
) -> Result<OutputPin<DtyImage>> {
    let active_light_count = lights.len();
    let (light_bindings, light_evaluations) = generate_light_bindings(active_light_count);

    let pbr_funcs = include_str!("./pbr_functions.wgsl");
    let template = include_str!("./light_fragment.wgsl");
    let shader_source = format!("{}\n{}", pbr_funcs, template)
        .replace("// {LIGHT_BINDINGS}", &light_bindings)
        .replace("// {LIGHT_EVALUATION}", &light_evaluations);

    let mut pass = DtnAllInOneFullscreenPass::new(&shader_source, COMPOSITE_FORMAT)?;
    pass.label = Some("Lighting".into());
    pass.blend = Some(wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
    });
    pass.render_size.connect(render_size);
    pass.input_pin("t_albedo")?
        .connect(gbuffer.output_pin_named("albedo_metallic")?)?;
    pass.input_pin("t_normal")?
        .connect(gbuffer.output_pin_named("normal_roughness")?)?;
    pass.input_pin("t_world_position")?
        .connect(gbuffer.output_pin_named("world_position")?)?;
    pass.input_pin("eye_pos")?.connect(eye_pos)?;

    // Feed lights to the lighting pass
    for (i, l) in lights.iter().enumerate() {
        let type_val = UintValue(l.light_type);
        let pos_val = Vec4Value(glam::Vec4::new(
            l.position[0],
            l.position[1],
            l.position[2],
            0.0,
        ));
        let dir_val = Vec4Value(glam::Vec4::new(
            l.direction[0],
            l.direction[1],
            l.direction[2],
            0.0,
        ));
        let color_val = Vec4Value(glam::Vec4::new(l.color[0], l.color[1], l.color[2], 0.0));
        let range_val = FloatValue(l.range);
        let angles_val = Vec4Value(glam::Vec4::new(
            l.inner_cone_angle,
            l.outer_cone_angle,
            0.0,
            0.0,
        ));

        let type_const = graph.add_node(DtnConstant::new(type_val));
        pass.input_pin(&format!("light_type_{i}"))?
            .connect(type_const)?;
        let pos_const = graph.add_node(DtnConstant::new(pos_val));
        pass.input_pin(&format!("light_pos_{i}"))?
            .connect(pos_const)?;
        let dir_const = graph.add_node(DtnConstant::new(dir_val));
        pass.input_pin(&format!("light_dir_{i}"))?
            .connect(dir_const)?;
        let color_const = graph.add_node(DtnConstant::new(color_val));
        pass.input_pin(&format!("light_color_{i}"))?
            .connect(color_const)?;
        let range_const = graph.add_node(DtnConstant::new(range_val));
        pass.input_pin(&format!("light_range_{i}"))?
            .connect(range_const)?;
        let angles_const = graph.add_node(DtnConstant::new(angles_val));
        pass.input_pin(&format!("light_angles_{i}"))?
            .connect(angles_const)?;
    }

    let composite = {
        let mut composite = DtnColorAttachment::new();
        composite
            .image
            .connect(gbuffer.output_pin_named("composite")?)?;
        graph.add_node(composite)
    };
    pass.color_attachment.connect(composite);

    Ok(graph.add_node(pass)?)
}

fn connect_material(
    graph: &mut IrGraph,
    pass: &mut DtnAllInOneMeshPass,
    mesh: &MeshData,
    render_size: OutputPin<DtyImageSize>,
) -> Result<()> {
    let material = &mesh.material;

    // The shader declares both colors as vec4, and a pin wants a producer of its
    // own type - a Color would need an explicit convert node in between.
    pass.input_pin("base_color")?
        .connect(
            graph.add_node(DtnConstant::new(Vec4Value(glam::Vec4::from_array(
                material.base_color,
            )))),
        )?;
    pass.input_pin("emissive")?
        .connect(graph.add_node(DtnConstant::new(Vec4Value(glam::Vec4::new(
            material.emissive[0],
            material.emissive[1],
            material.emissive[2],
            1.0,
        )))))?;
    pass.input_pin("metallic")?
        .connect(graph.add_node(DtnConstant::new(FloatValue(material.metallic))))?;
    pass.input_pin("roughness")?
        .connect(graph.add_node(DtnConstant::new(FloatValue(material.roughness))))?;

    let mut flags: u32 = 0;
    if material.unlit {
        flags |= 1;
    }
    if material.is_masked {
        flags |= 2;
    }
    pass.input_pin("flags")?
        .connect(graph.add_node(DtnConstant::new(UintValue(flags))))?;
    pass.input_pin("alpha_cutoff")?
        .connect(graph.add_node(DtnConstant::new(FloatValue(material.alpha_cutoff))))?;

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
                    texture.address_mode_u,
                    texture.address_mode_v,
                ),
            ),
            None => (
                flat_fallback_image(graph, render_size, fallback),
                // A flat fallback is one colour - filtering it is pointless.
                sampler(
                    graph,
                    SamplerFilter::Nearest,
                    MipmapMode::Off,
                    1,
                    SamplerAddressMode::Clamp,
                    SamplerAddressMode::Clamp,
                ),
            ),
        };
        pass.input_pin(&format!("t_{name}"))?.connect(image)?;
        pass.input_pin(&format!("s_{name}"))?.connect(sampler)?;
    }

    Ok(())
}

/// Only the *bytes* differ between an external and an embedded texture; both go
/// through the same decode.
fn texture_image(graph: &mut IrGraph, texture: &TextureInfo) -> OutputPin<DtyImage> {
    let bytes = match &texture.source {
        TextureSource::File(path) => {
            let mut file = DtnLoadFile::new();
            file.path
                .connect(graph.add_node(DtnConstant::new(PathValue::new(path))));
            graph.add_node(file)
        }
        TextureSource::InMemory(bytes) => graph.add_node(DtnEmbeddedFile::new(bytes.clone())),
    };
    let mut decode = DtnDecodeImage::new();
    decode.data.connect(bytes);
    graph.add_node(decode)
}

fn flat_fallback_image(
    graph: &mut IrGraph,
    render_size: OutputPin<DtyImageSize>,
    color: ColorValue,
) -> OutputPin<DtyImage> {
    let mut flat = DtnFlatColorImage::new();
    flat.color.connect(graph.add_node(DtnConstant::new(color)));
    flat.size.connect(render_size);
    graph.add_node(flat)
}

fn sampler(
    graph: &mut IrGraph,
    filter: SamplerFilter,
    mipmap: MipmapMode,
    anisotropy: u16,
    address_mode_u: SamplerAddressMode,
    address_mode_v: SamplerAddressMode,
) -> OutputPin<DtySampler> {
    let mut sampler = DtnSampler::new();
    let filter = graph.add_node(DtnConstant::new(filter));
    sampler.magnification.connect(filter);
    sampler.minification.connect(filter);
    sampler
        .mipmap_mode
        .connect(graph.add_node(DtnConstant::new(mipmap)));
    sampler.set_address_mode_u(graph.add_node(DtnConstant::new(address_mode_u)));
    sampler.set_address_mode_v(graph.add_node(DtnConstant::new(address_mode_v)));
    sampler.anisotropy = anisotropy;
    graph.add_node(sampler)
}
