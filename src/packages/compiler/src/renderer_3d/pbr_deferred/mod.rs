use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::gpu_helpers::{
    DtnAllInOneComputePass, DtnConstantSampler, DtnFullscreenPass, DtnInitialColorAttachment,
    DtnInitialDepthStencilAttachment, DtnMeshPass, NO_ANISOTROPY, TextureReads, UniformFields,
};
use crate::image::DtnLoadImage;
use crate::ir::{
    DtnColorAttachment, DtnConstant, DtnDecodeImage, DtnDepthStencilAttachment, DtnEmbeddedFile,
    DtnFlatColorImage, DtnFlatImage, DtnUninitializedImage, IrGraph, default_depth_stencil_state,
};
use crate::pin::{
    InputPin, InputPinGroup, IntoOutputPin, OutputPin, OutputPinSpec, OutputPins,
    TypedAtConstruction,
};
use crate::renderer_3d::model_parsing::{
    LightData, MeshData, ModelData, TextureInfo, TextureSource,
};
use crate::renderer_3d::{WORLD_POSITION_ENCODING, connect_eye_pos};
use runtime::gpu::texel_conversion::TexelConversion;
use runtime::operations::prelude::{
    DataType, DtyBool, DtyColorAttachment, DtyImageSize, DtyMatrix4, DtyNumber, DtyPath,
    DtyPosition3D, DtySampler, FilePixels, MipmapMode, SamplerAddressMode, SamplerAddressModes,
    SamplerFilter,
};
use runtime::operations::wgpu;
use runtime::texture_format_of;
use slots::prelude::{
    AngleValue, ColorValue, Direction3DValue, ImageSizeValue, IntegerValue, NormalizedValue,
    NumberValue, PathValue, Position3DValue, RadianceValue, Vector4Value,
};
use slots::{
    AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, AngleUnit, Backdrop, BoolWidth,
    ColorAccepts, ColorLosses, ColorParts, ColorRange, ColorSpace, ColorStorage, CoordinateSpace,
    DirectionStorage, Encoding, FloatWidth, InheritedRole, NormalizedWidth, Part, RadianceParts,
    RadianceToColor, RadianceUnit, Shape, SimpleType, SlotType, TypeKind,
};
use utils::OptionExt;
use utils::Result;

/// The surface's colour, linear: 8 bits would band it. A masked surface's
/// alpha only decides whether it is drawn. A reflectance, in [0, 1].
const ALBEDO_ENCODING: Encoding = Encoding::Color {
    storage: ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
    space: ColorSpace::LinearSrgb,
    alpha: AlphaEncoding::Opaque,
};
const METALLIC_ENCODING: Encoding = Encoding::Normalized(NormalizedWidth::U8);
/// The surface normal, in the scene's frame, stored as it is.
const NORMAL_ENCODING: Encoding = Encoding::Direction3D {
    storage: DirectionStorage::Float(FloatWidth::F16),
    space: CoordinateSpace::World,
};
const ROUGHNESS_ENCODING: Encoding = Encoding::Normalized(NormalizedWidth::F16);
/// The lit image the composite writes, and the renderer outputs:
/// `Radiance`, which the root, or any reader of a `Color`, shows tonemapped.
const COMPOSITE_ENCODING: Encoding = Encoding::Radiance {
    width: FloatWidth::F16,
    unit: RadianceUnit::Relative,
    alpha: AlphaEncoding::Straight,
};
/// The material's baked occlusion; above 0 wherever a surface was drawn, so
/// the SSAO passes read it as coverage too.
const OCCLUSION_ENCODING: Encoding = Encoding::Normalized(NormalizedWidth::F16);
/// What the SSAO passes compute: how much ambient light reaches a pixel.
const AMBIENT_OCCLUSION_ENCODING: Encoding = Encoding::Normalized(NormalizedWidth::U8);
/// What the image-based lighting precomputes from the environment: `Radiance`,
/// with no alpha.
const IBL_ENCODING: Encoding = Encoding::Radiance {
    width: FloatWidth::F16,
    unit: RadianceUnit::Relative,
    alpha: AlphaEncoding::Opaque,
};
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// What the pre-`DtnSampler` `TextureSampling::Trilinear` used for model
/// textures, kept so the sampling matches what the reference images were
/// rendered with.
const MODEL_TEXTURE_ANISOTROPY: u16 = 16;

#[derive(Clone)]
struct IblResources {
    irradiance_image: OutputPin<TypedAtConstruction>,
    irradiance_sampler: OutputPin<DtySampler>,
    prefiltered_images: Vec<OutputPin<TypedAtConstruction>>,
    prefiltered_sampler: OutputPin<DtySampler>,
    brdf_lut_image: OutputPin<TypedAtConstruction>,
    brdf_lut_sampler: OutputPin<DtySampler>,
}

/// Deferred PBR: one G-buffer `DtnMeshPass` per mesh writing its targets
/// (`TARGETS`) plus depth, followed by SSAO compute and blur passes, then a single
/// `DtnFullscreenPass` accumulating light into the composite target, and the
/// skybox. Outputs the lit image, `Radiance`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnPbrDeferredRenderer {
    pub label: Option<String>,
    #[data_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    pub view_proj: InputPin<DtyMatrix4>,
    // TODO(Slots) a world `Position3D` in its length unit, once the length units are designed (`LengthUnit`): until then a position value holds no encoding to declare.
    #[data_node(accepts = ::slots::Accepts::Any)]
    pub eye_pos: InputPin<DtyPosition3D>,
    pub inv_view_proj: InputPin<DtyMatrix4>,
    pub lighting: InputPin<DtyPath>,
    pub render_skybox: InputPin<DtyBool>,
    pub ao_radius: InputPin<DtyNumber>,
    pub ao_intensity: InputPin<DtyNumber>,
    pub ao_bias: InputPin<DtyNumber>,
    model_data: ModelData,
}

impl DtnPbrDeferredRenderer {
    pub fn new(model_data: ModelData) -> Self {
        Self {
            model_data,
            ..Self::default()
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", self.data_type())]
    }
}

impl DynOutputNode for DtnPbrDeferredRenderer {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(SimpleType::storing(
            &COMPOSITE_ENCODING,
            Shape::Image,
        )))
    }
}

impl TypedDataNode for DtnPbrDeferredRenderer {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let render_size = self.render_size.require_producer()?;
        let view_proj = self.view_proj.require_producer()?;
        let eye_pos = self.eye_pos.require_producer()?;
        let inv_view_proj = self.inv_view_proj.require_producer()?;
        let lighting = self.lighting.require_producer()?;
        let render_skybox = self.render_skybox.require_producer()?;
        let ao_radius = self.ao_radius.require_producer()?;
        let ao_intensity = self.ao_intensity.require_producer()?;
        let ao_bias = self.ao_bias.require_producer()?;

        let mut texture_images = TextureImages::default();

        // --- IBL Resources Setup ---
        let env_image = {
            let mut load = DtnLoadImage::new();
            // The environment's `Radiance`, whatever file holds it.
            load.pixels = FilePixels::Radiance;
            load.path.connect(lighting);
            graph.add_node(load)?
        };
        let env_sampler = graph.add_node(DtnConstantSampler::new(
            SamplerFilter::Linear,
            MipmapMode::Linear,
            NO_ANISOTROPY,
            SamplerAddressModes {
                u: SamplerAddressMode::Repeat,
                v: SamplerAddressMode::Clamp,
                w: SamplerAddressMode::Clamp,
            },
        ));

        let irradiance_image = {
            let mut pass = DtnAllInOneComputePass::new(
                include_str!("./irradiance_compute.wgsl"),
                TextureReads::All(linear_light()),
            )?;
            pass.label = Some("IBL Irradiance Compute".into());
            let irr_size = graph.add_node(DtnConstant::new(ImageSizeValue(utils::ImageSize::new(
                64, 32,
            )?)));
            pass.output_size()?.connect(irr_size);
            pass.input_pin("output_irradiance")?
                .connect(ibl_target(graph, irr_size)?)?;
            pass.declare_radiance_target("output_irradiance")?;
            let count_x = graph.add_node(DtnConstant::new(IntegerValue(64)));
            let count_y = graph.add_node(DtnConstant::new(IntegerValue(32)));
            pass.invocation_count_x.connect(count_x);
            pass.set_invocation_count_y(count_y);
            pass.input_pin("t_environment")?
                .connect(env_image.clone())?;
            pass.input_pin("s_environment")?.connect(env_sampler)?;
            graph
                .add_node(pass)?
                .output_pin_named("output_irradiance")?
        };
        let irradiance_sampler = graph.add_node(DtnConstantSampler::new(
            SamplerFilter::Linear,
            MipmapMode::Off,
            NO_ANISOTROPY,
            SamplerAddressModes {
                u: SamplerAddressMode::Repeat,
                v: SamplerAddressMode::Clamp,
                w: SamplerAddressMode::Clamp,
            },
        ));

        let mut prefiltered_images = Vec::new();
        let prefilter_wgsl = include_str!("./prefilter_compute.wgsl");
        let prefilter_size = graph.add_node(DtnConstant::new(ImageSizeValue(
            utils::ImageSize::new(256, 128)?,
        )));
        let pf_count_x = graph.add_node(DtnConstant::new(IntegerValue(256)));
        let pf_count_y = graph.add_node(DtnConstant::new(IntegerValue(128)));

        for i in 0..5 {
            let roughness = (i as f64) / 4.0;
            let mut pass =
                DtnAllInOneComputePass::new(prefilter_wgsl, TextureReads::All(linear_light()))?;
            pass.label = Some(format!("IBL Prefilter Roughness {roughness:.2}"));
            pass.output_size()?.connect(prefilter_size);
            pass.input_pin("output_prefiltered")?
                .connect(ibl_target(graph, prefilter_size)?)?;
            pass.declare_radiance_target("output_prefiltered")?;
            pass.invocation_count_x.connect(pf_count_x);
            pass.set_invocation_count_y(pf_count_y);
            pass.input_pin("t_environment")?
                .connect(env_image.clone())?;
            pass.input_pin("s_environment")?.connect(env_sampler)?;
            let roughness_const = graph.add_node(DtnConstant::new(NumberValue(roughness)));
            pass.input_pin("roughness")?.connect(roughness_const)?;
            let out = graph
                .add_node(pass)?
                .output_pin_named("output_prefiltered")?;
            prefiltered_images.push(out);
        }

        let prefiltered_sampler = graph.add_node(DtnConstantSampler::new(
            SamplerFilter::Linear,
            MipmapMode::Off,
            NO_ANISOTROPY,
            SamplerAddressModes {
                u: SamplerAddressMode::Repeat,
                v: SamplerAddressMode::Clamp,
                w: SamplerAddressMode::Clamp,
            },
        ));

        let brdf_lut_image = {
            let bytes = graph.add_node(DtnEmbeddedFile::new(std::sync::Arc::new(
                include_bytes!("./brdf_lut.png").to_vec(),
            )));
            let mut decode = DtnDecodeImage::new();
            // Two numbers per texel, a scale and a bias, in its red and green.
            decode.pixels = FilePixels::Vector4;
            decode.data.connect(bytes);
            graph.add_node(decode)
        };
        let brdf_lut_sampler = graph.add_node(DtnConstantSampler::new(
            SamplerFilter::Linear,
            MipmapMode::Off,
            NO_ANISOTROPY,
            SamplerAddressModes {
                u: SamplerAddressMode::Clamp,
                v: SamplerAddressMode::Clamp,
                w: SamplerAddressMode::Clamp,
            },
        ));

        let ibl = IblResources {
            irradiance_image,
            irradiance_sampler,
            prefiltered_images,
            prefiltered_sampler,
            brdf_lut_image,
            brdf_lut_sampler,
        };

        // --- G-Buffer Pass ---
        let mut opaque_meshes = Vec::new();
        let mut transparent_meshes = Vec::new();
        for (i, mesh) in self.model_data.meshes.iter().enumerate() {
            if mesh.material.is_transparent {
                transparent_meshes.push((i, mesh));
            } else {
                opaque_meshes.push((i, mesh));
            }
        }

        // One per way the base colour is read: a masked material's alpha
        // cuts it out, an opaque one's is none, so its colour is never lost
        // where the texture's alpha is 0 (its mip chain filters it plainly).
        let gbuffer_template = |base_color: Accepts| -> Result<DtnMeshPass> {
            let mut template = DtnMeshPass::new(
                include_str!("./gbuffer_vertex.wgsl"),
                include_str!("./gbuffer_fragment.wgsl"),
                material_texture_reads(base_color, Vec::new()),
            )?;
            template.primitive_state = wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                polygon_mode: wgpu::PolygonMode::Fill,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            };
            template.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
            declare_mesh_attributes(&mut template)?;
            template.input_pin("view_proj")?.connect(view_proj)?;
            connect_eye_pos(&mut template, eye_pos)?;
            Ok(template)
        };
        let mut masked_template = None;
        let mut without_alpha_template = None;

        let mut previous_pass: Option<OutputPins> = None;
        for (i, mesh) in opaque_meshes {
            let material = &mesh.material;
            let template = if material.is_masked {
                &mut masked_template
            } else {
                &mut without_alpha_template
            };
            let mut pass = match template {
                Some(template) => DtnMeshPass::clone(template),
                None => {
                    let base_color = if material.is_masked {
                        linear_light()
                    } else {
                        linear_light_ignoring_alpha()
                    };
                    template.insert(gbuffer_template(base_color)?).clone()
                }
            };
            pass.label = Some(format!("GBuffer {i}"));

            if material.double_sided {
                pass.primitive_state.cull_mode = None;
            }

            match &previous_pass {
                // Subsequent passes load the previous pass's targets.
                Some(previous) => {
                    for (target, encoding) in TARGETS {
                        let attachment = {
                            let mut color = DtnColorAttachment::new();
                            color.image.connect(previous.output_pin_named(target)?)?;
                            graph.add_node(color)
                        };
                        add_target(&mut pass, target, &encoding, attachment)?;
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
                    for (target, encoding) in TARGETS {
                        // A colour without alpha holds 1 in its alpha channel.
                        let clear_color = if encoding.alpha() == Some(AlphaEncoding::Opaque) {
                            ColorValue::BLACK
                        } else {
                            ColorValue::TRANSPARENT
                        };
                        let attachment = {
                            let mut attachment = DtnInitialColorAttachment::new(encoding)?;
                            attachment.size.connect(render_size);
                            attachment
                                .clear_color
                                .connect(graph.add_node(DtnConstant::new(clear_color)));
                            graph.add_node(attachment)?
                        };
                        add_target(&mut pass, target, &encoding, attachment)?;
                    }
                    let depth_attachment = {
                        let mut depth = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
                        depth.size.connect(render_size);
                        graph.add_node(depth)?
                    };
                    pass.set_depth_stencil_attachment(depth_attachment);
                }
            }

            connect_material(graph, &mut pass, mesh, render_size, &mut texture_images)?;

            let vertex_count = mesh.vertex_count();
            pass.add_baked_vertex_buffer(
                graph,
                &["position"],
                wgpu::VertexStepMode::Vertex,
                mesh.positions.clone(),
            )?;
            pass.add_baked_vertex_buffer(
                graph,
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
                pass.add_baked_vertex_buffer(
                    graph,
                    &[attribute],
                    wgpu::VertexStepMode::Vertex,
                    data,
                )?;
            }
            if let Some(indices) = mesh.indices.clone() {
                pass.set_baked_indices(graph, indices);
            }

            previous_pass = Some(graph.add_node(pass)?);
        }

        let gbuffer = previous_pass.context("the model has no opaque meshes to render")?;
        let depth_buffer = gbuffer.output_pin_named("depth")?;

        // --- SSAO Pass ---
        let ssao_kernel_size = 32;
        let mut kernel_str = format!(
            "var<private> kernel: array<vec3<f32>, {ssao_kernel_size}> = array<vec3<f32>, {ssao_kernel_size}>(\n"
        );
        let mut seed = 1337u32;
        let mut rand_f32 = || -> f32 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as f32) / (u32::MAX as f32)
        };
        for i in 0..ssao_kernel_size {
            let sample = glam::Vec3::new(
                rand_f32() * 2.0 - 1.0,
                rand_f32() * 2.0 - 1.0,
                rand_f32() * 0.9 + 0.1,
            )
            .normalize()
                * (0.1 + 0.9 * (i as f32 / ssao_kernel_size as f32).powi(2));
            kernel_str.push_str(&format!(
                "    vec3<f32>({:.5}, {:.5}, {:.5}),\n",
                sample.x, sample.y, sample.z
            ));
        }
        kernel_str.push_str(");\n\n");

        let mut noise_str =
            "var<private> noise: array<vec2<f32>, 16> = array<vec2<f32>, 16>(\n".to_string();
        for _ in 0..16 {
            let sample =
                glam::Vec2::new(rand_f32() * 2.0 - 1.0, rand_f32() * 2.0 - 1.0).normalize();
            noise_str.push_str(&format!(
                "    vec2<f32>({:.5}, {:.5}),\n",
                sample.x, sample.y
            ));
        }
        noise_str.push_str(");");

        let ssao_frag = include_str!("./ssao_fragment.wgsl")
            .replace("// {SSAO_KERNEL}", &kernel_str)
            .replace("// {SSAO_NOISE}", &noise_str);
        let mut ssao_pass = DtnFullscreenPass::new(
            &ssao_frag,
            texture_format_of(&AMBIENT_OCCLUSION_ENCODING)?,
            TextureReads::ByName(vec![
                ("t_world_position".to_owned(), world_positions()),
                ("t_normal".to_owned(), directions(CoordinateSpace::World)),
                ("t_occlusion".to_owned(), numbers_in_zero_one()),
            ]),
        )?;
        ssao_pass.label = Some("SSAO Compute".into());
        ssao_pass
            .input_pin("t_world_position")?
            .connect(gbuffer.output_pin_named("world_position")?)?;
        ssao_pass
            .input_pin("s_world_position")?
            .connect(graph.add_node(DtnConstantSampler::new(
                SamplerFilter::Nearest,
                MipmapMode::Off,
                NO_ANISOTROPY,
                SamplerAddressModes::default(),
            )))?;
        ssao_pass
            .input_pin("t_normal")?
            .connect(gbuffer.output_pin_named("normal")?)?;
        ssao_pass
            .input_pin("t_occlusion")?
            .connect(gbuffer.output_pin_named("occlusion")?)?;
        ssao_pass
            .input_pin("s_normal")?
            .connect(graph.add_node(DtnConstantSampler::new(
                SamplerFilter::Nearest,
                MipmapMode::Off,
                NO_ANISOTROPY,
                SamplerAddressModes::default(),
            )))?;
        ssao_pass.input_pin("view_proj")?.connect(view_proj)?;
        connect_eye_pos(&mut ssao_pass, eye_pos)?;
        ssao_pass.input_pin("radius")?.connect(ao_radius)?;
        ssao_pass.input_pin("bias")?.connect(ao_bias)?;
        ssao_pass.input_pin("intensity")?.connect(ao_intensity)?;
        let kernel_size_val =
            graph.add_node(DtnConstant::new(IntegerValue(ssao_kernel_size as i64)));
        ssao_pass
            .input_pin("kernel_size")?
            .connect(kernel_size_val)?;
        let ssao_attachment = {
            let mut initial = DtnInitialColorAttachment::new(AMBIENT_OCCLUSION_ENCODING)?;
            initial.size.connect(render_size);
            initial
                .clear_color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(1.0, 1.0, 1.0, 1.0))));
            graph.add_node(initial)?
        };
        ssao_pass.color_attachment.connect(ssao_attachment);
        let ssao_image = graph.add_node(ssao_pass)?;

        let mut blur_pass = DtnFullscreenPass::new(
            include_str!("./ssao_blur_fragment.wgsl"),
            texture_format_of(&AMBIENT_OCCLUSION_ENCODING)?,
            TextureReads::ByName(vec![
                ("t_ao".to_owned(), numbers_in_zero_one()),
                ("t_world_position".to_owned(), world_positions()),
                ("t_normal".to_owned(), directions(CoordinateSpace::World)),
                ("t_occlusion".to_owned(), numbers_in_zero_one()),
            ]),
        )?;
        blur_pass.label = Some("SSAO Blur".into());
        blur_pass.input_pin("t_ao")?.connect(ssao_image)?;
        blur_pass
            .input_pin("s_ao")?
            .connect(graph.add_node(DtnConstantSampler::new(
                SamplerFilter::Linear,
                MipmapMode::Off,
                NO_ANISOTROPY,
                SamplerAddressModes::default(),
            )))?;
        blur_pass
            .input_pin("t_world_position")?
            .connect(gbuffer.output_pin_named("world_position")?)?;
        blur_pass
            .input_pin("s_world_position")?
            .connect(graph.add_node(DtnConstantSampler::new(
                SamplerFilter::Nearest,
                MipmapMode::Off,
                NO_ANISOTROPY,
                SamplerAddressModes::default(),
            )))?;
        blur_pass
            .input_pin("t_normal")?
            .connect(gbuffer.output_pin_named("normal")?)?;
        blur_pass
            .input_pin("t_occlusion")?
            .connect(gbuffer.output_pin_named("occlusion")?)?;
        blur_pass
            .input_pin("s_normal")?
            .connect(graph.add_node(DtnConstantSampler::new(
                SamplerFilter::Nearest,
                MipmapMode::Off,
                NO_ANISOTROPY,
                SamplerAddressModes::default(),
            )))?;
        let blur_attachment = {
            let mut initial = DtnInitialColorAttachment::new(AMBIENT_OCCLUSION_ENCODING)?;
            initial.size.connect(render_size);
            initial
                .clear_color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(1.0, 1.0, 1.0, 1.0))));
            graph.add_node(initial)?
        };
        blur_pass.color_attachment.connect(blur_attachment);
        let ao_texture = graph.add_node(blur_pass)?;

        let mut current_image = lighting_pass(
            graph,
            &gbuffer,
            eye_pos,
            &self.model_data.lights,
            &ibl,
            ao_texture.clone(),
        )?
        .into_output_pin();

        if !transparent_meshes.is_empty() {
            let (light_bindings, light_evaluations) =
                generate_light_bindings(self.model_data.lights.len());
            let pbr_funcs = include_str!("./pbr_functions.wgsl");
            let forward_frag_template = include_str!("./forward_fragment.wgsl");
            let forward_frag = forward_frag_template
                .replace("// {LIGHT_BINDINGS}", &light_bindings)
                .replace("// {LIGHT_EVALUATION}", &light_evaluations);
            let combined_frag = format!("{}\n{}", pbr_funcs, forward_frag);

            let mut forward_template = DtnMeshPass::new(
                include_str!("./gbuffer_vertex.wgsl"),
                &combined_frag,
                material_texture_reads(
                    linear_light(),
                    [
                        "t_irradiance",
                        "t_prefiltered_0",
                        "t_prefiltered_1",
                        "t_prefiltered_2",
                        "t_prefiltered_3",
                        "t_prefiltered_4",
                    ]
                    .into_iter()
                    .map(|name| (name.to_owned(), linear_light_without_alpha()))
                    .chain([
                        ("t_opaque_background".to_owned(), linear_light()),
                        ("t_brdf_lut".to_owned(), vectors()),
                        ("t_ao".to_owned(), numbers_in_zero_one()),
                    ])
                    .collect(),
                ),
            )?;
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
            declare_mesh_attributes(&mut forward_template)?;
            forward_template
                .input_pin("view_proj")?
                .connect(view_proj)?;
            connect_eye_pos(&mut forward_template, eye_pos)?;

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
                    color.image.connect(current_image.clone())?;
                    graph.add_node(color)
                };

                let mut color_state =
                    wgpu::ColorTargetState::from(texture_format_of(&COMPOSITE_ENCODING)?);
                color_state.blend = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
                pass.add_color_target("composite", color_state, attachment)?;
                pass.declare_radiance_target("composite")?;

                pass.input_pin("t_opaque_background")?
                    .connect(current_image)?;
                pass.input_pin("s_opaque_background")?
                    .connect(graph.add_node(DtnConstantSampler::new(
                        SamplerFilter::Linear,
                        MipmapMode::Off,
                        NO_ANISOTROPY,
                        SamplerAddressModes::default(),
                    )))?;

                let depth_attachment = {
                    let mut d = DtnDepthStencilAttachment::new();
                    d.depth.connect(depth_buffer.clone())?;
                    graph.add_node(d)
                };
                pass.set_depth_stencil_attachment(depth_attachment);

                connect_material(graph, &mut pass, mesh, render_size, &mut texture_images)?;

                // Feed IBL resources to forward pass
                pass.input_pin("t_irradiance")?
                    .connect(ibl.irradiance_image.clone())?;
                pass.input_pin("s_irradiance")?
                    .connect(ibl.irradiance_sampler)?;
                for (j, pf_img) in ibl.prefiltered_images.iter().enumerate() {
                    pass.input_pin(&format!("t_prefiltered_{j}"))?
                        .connect(pf_img.clone())?;
                }
                pass.input_pin("s_prefiltered")?
                    .connect(ibl.prefiltered_sampler)?;
                pass.input_pin("t_brdf_lut")?
                    .connect(ibl.brdf_lut_image.clone())?;
                pass.input_pin("s_brdf_lut")?
                    .connect(ibl.brdf_lut_sampler)?;
                pass.input_pin("t_ao")?.connect(ao_texture.clone())?;
                pass.input_pin("s_ao")?
                    .connect(graph.add_node(DtnConstantSampler::new(
                        SamplerFilter::Linear,
                        MipmapMode::Off,
                        NO_ANISOTROPY,
                        SamplerAddressModes::default(),
                    )))?;

                connect_lights(graph, &mut pass, &self.model_data.lights)?;

                let vertex_count = mesh.vertex_count();
                pass.add_baked_vertex_buffer(
                    graph,
                    &["position"],
                    wgpu::VertexStepMode::Vertex,
                    mesh.positions.clone(),
                )?;
                pass.add_baked_vertex_buffer(
                    graph,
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
                    pass.add_baked_vertex_buffer(
                        graph,
                        &[attribute],
                        wgpu::VertexStepMode::Vertex,
                        data,
                    )?;
                }
                if let Some(indices) = mesh.indices.clone() {
                    pass.set_baked_indices(graph, indices);
                }

                let executed_pass = graph.add_node(pass)?;
                current_image = executed_pass.output_pin_named("composite")?;
            }
        }

        skybox_pass(
            graph,
            render_size,
            current_image,
            env_image,
            env_sampler,
            inv_view_proj,
            eye_pos,
            render_skybox,
        )
    }
}

/// Feeds the G-buffer target `name`, stored as `encoding`, with
/// `attachment`: an image of its encoding's kind, the composite's
/// `Radiance`.
fn add_target(
    pass: &mut DtnMeshPass,
    name: &str,
    encoding: &Encoding,
    attachment: OutputPin<DtyColorAttachment>,
) -> Result<()> {
    pass.add_color_target(name, texture_format_of(encoding)?.into(), attachment)?;
    if encoding.kind() == TypeKind::Radiance {
        pass.declare_radiance_target(name)?;
    }
    Ok(())
}

/// The G-buffer's color targets, and what each holds: one per thing, each of
/// its own type, none packed into another's channels - packing them is a
/// layout the compiler would choose, which waits for Bundles to have one
/// (`255-Bundles Erased at Codegen.md`).
const TARGETS: [(&str, Encoding); 7] = [
    ("albedo", ALBEDO_ENCODING),
    ("metallic", METALLIC_ENCODING),
    ("normal", NORMAL_ENCODING),
    ("roughness", ROUGHNESS_ENCODING),
    ("composite", COMPOSITE_ENCODING),
    ("world_position", WORLD_POSITION_ENCODING),
    ("occlusion", OCCLUSION_ENCODING),
];

/// The WGSL for one uniform-backed light per active light, and the calls
/// evaluating them - spliced into the `// {LIGHT_BINDINGS}` / `// {LIGHT_EVALUATION}`
/// markers of whichever shader shades them.
fn generate_light_bindings(active_light_count: usize) -> (String, String) {
    let mut light_fields = String::new();
    let mut light_evaluations = String::new();

    for i in 0..active_light_count {
        light_fields.push_str(&format!(
            "    light_type_{i}: u32,\n    light_pos_{i}: vec3<f32>,\n    light_dir_{i}: vec3<f32>,\n    light_color_{i}: vec4<f32>,\n    light_range_{i}: f32,\n    light_inner_cone_{i}: f32,\n    light_outer_cone_{i}: f32,\n"
        ));

        light_evaluations.push_str(&format!(
            r#"
        if (lights.light_type_{i} != 0u) {{
            Lo += evaluate_punctual_light(
                lights.light_type_{i},
                lights.light_pos_{i},
                lights.light_dir_{i},
                lights.light_color_{i}.rgb,
                lights.light_range_{i},
                vec2<f32>(lights.light_inner_cone_{i}, lights.light_outer_cone_{i}),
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

#[expect(
    clippy::too_many_arguments,
    reason = "one argument per input pin of the skybox pass; a struct would only carry them across one call"
)]
fn skybox_pass(
    graph: &mut IrGraph,
    render_size: OutputPin<DtyImageSize>,
    lit_image: OutputPin<TypedAtConstruction>,
    env_image: OutputPin<TypedAtConstruction>,
    env_sampler: OutputPin<DtySampler>,
    inv_view_proj: OutputPin<DtyMatrix4>,
    eye_pos: OutputPin<DtyPosition3D>,
    render_skybox: OutputPin<DtyBool>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut pass = DtnFullscreenPass::new(
        include_str!("./skybox_fragment.wgsl"),
        texture_format_of(&COMPOSITE_ENCODING)?,
        TextureReads::All(linear_light()),
    )?;
    pass.label = Some("Skybox".into());
    pass.declare_radiance_target()?;
    pass.input_pin("t_lit")?.connect(lit_image)?;
    pass.input_pin("t_environment")?.connect(env_image)?;
    pass.input_pin("s_environment")?.connect(env_sampler)?;
    pass.input_pin("inv_view_proj")?.connect(inv_view_proj)?;
    connect_eye_pos(&mut pass, eye_pos)?;
    pass.declare_uniform_field("render_skybox", Encoding::Bool(BoolWidth::U32), None)?;
    pass.input_pin("render_skybox")?.connect(render_skybox)?;

    let composite = {
        let mut initial = DtnInitialColorAttachment::new(COMPOSITE_ENCODING)?;
        initial.size.connect(render_size);
        initial
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(initial)?
    };
    pass.color_attachment.connect(composite);

    graph.add_node(pass)
}

/// A bufferless fullscreen pass reading the G-buffer and accumulating light into
/// its composite target, so it blends additively into that image rather than
/// clearing a fresh one.
fn lighting_pass(
    graph: &mut IrGraph,
    gbuffer: &OutputPins,
    eye_pos: OutputPin<DtyPosition3D>,
    lights: &[LightData],
    ibl: &IblResources,
    ao_texture: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let active_light_count = lights.len();
    let (light_bindings, light_evaluations) = generate_light_bindings(active_light_count);

    let pbr_funcs = include_str!("./pbr_functions.wgsl");
    let template = include_str!("./light_fragment.wgsl");
    let shader_source = format!("{}\n{}", pbr_funcs, template)
        .replace("// {LIGHT_BINDINGS}", &light_bindings)
        .replace("// {LIGHT_EVALUATION}", &light_evaluations);

    let mut pass = DtnFullscreenPass::new(
        &shader_source,
        texture_format_of(&COMPOSITE_ENCODING)?,
        TextureReads::ByName(vec![
            ("t_albedo".to_owned(), linear_light_without_alpha()),
            ("t_metallic".to_owned(), numbers_in_zero_one()),
            ("t_normal".to_owned(), directions(CoordinateSpace::World)),
            ("t_roughness".to_owned(), numbers_in_zero_one()),
            ("t_world_position".to_owned(), world_positions()),
            ("t_occlusion".to_owned(), numbers_in_zero_one()),
            ("t_ao".to_owned(), numbers_in_zero_one()),
            ("t_irradiance".to_owned(), linear_light_without_alpha()),
            ("t_prefiltered_0".to_owned(), linear_light_without_alpha()),
            ("t_prefiltered_1".to_owned(), linear_light_without_alpha()),
            ("t_prefiltered_2".to_owned(), linear_light_without_alpha()),
            ("t_prefiltered_3".to_owned(), linear_light_without_alpha()),
            ("t_prefiltered_4".to_owned(), linear_light_without_alpha()),
            ("t_brdf_lut".to_owned(), vectors()),
        ]),
    )?;
    pass.label = Some("Lighting".into());
    pass.declare_radiance_target()?;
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
    for target in [
        "albedo",
        "metallic",
        "normal",
        "roughness",
        "world_position",
        "occlusion",
    ] {
        pass.input_pin(&format!("t_{target}"))?
            .connect(gbuffer.output_pin_named(target)?)?;
    }
    connect_eye_pos(&mut pass, eye_pos)?;

    // AO
    pass.input_pin("t_ao")?.connect(ao_texture)?;
    pass.input_pin("s_ao")?
        .connect(graph.add_node(DtnConstantSampler::new(
            SamplerFilter::Linear,
            MipmapMode::Off,
            NO_ANISOTROPY,
            SamplerAddressModes::default(),
        )))?;

    // Feed IBL resources to lighting pass
    pass.input_pin("t_irradiance")?
        .connect(ibl.irradiance_image.clone())?;
    pass.input_pin("s_irradiance")?
        .connect(ibl.irradiance_sampler)?;
    for (i, pf_img) in ibl.prefiltered_images.iter().enumerate() {
        pass.input_pin(&format!("t_prefiltered_{i}"))?
            .connect(pf_img.clone())?;
    }
    pass.input_pin("s_prefiltered")?
        .connect(ibl.prefiltered_sampler)?;
    pass.input_pin("t_brdf_lut")?
        .connect(ibl.brdf_lut_image.clone())?;
    pass.input_pin("s_brdf_lut")?
        .connect(ibl.brdf_lut_sampler)?;

    connect_lights(graph, &mut pass, lights)?;

    let composite = {
        let mut composite = DtnColorAttachment::new();
        composite
            .image
            .connect(gbuffer.output_pin_named("composite")?)?;
        graph.add_node(composite)
    };
    pass.color_attachment.connect(composite);

    graph.add_node(pass)
}

fn connect_material(
    graph: &mut IrGraph,
    pass: &mut DtnMeshPass,
    mesh: &MeshData,
    render_size: OutputPin<DtyImageSize>,
    texture_images: &mut TextureImages,
) -> Result<()> {
    let material = &mesh.material;

    pass.declare_uniform_field("base_color", MATERIAL_COLOR_ENCODING, None)?;
    pass.input_pin("base_color")?
        .connect(graph.add_node(DtnConstant::new(color_value_of_linear(
            material.base_color,
        )?)))?;
    pass.declare_uniform_field("emissive", RadianceValue::ENCODING, None)?;
    let [red, green, blue] = material.emissive;
    pass.input_pin("emissive")?
        .connect(graph.add_node(DtnConstant::new(RadianceValue::new(red, green, blue, 1.0))))?;
    pass.input_pin("metallic")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(material.metallic.into()))))?;
    pass.input_pin("roughness")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(material.roughness.into()))))?;

    let mut flags: u32 = 0;
    if material.unlit {
        flags |= 1;
    }
    if material.is_masked {
        flags |= 2;
    }
    if material.has_transmission {
        flags |= 4;
    }
    pass.input_pin("flags")?
        .connect(graph.add_node(DtnConstant::new(IntegerValue(flags.into()))))?;
    pass.input_pin("alpha_cutoff")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(material.alpha_cutoff.into()))))?;
    pass.input_pin("occlusion_strength")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(
            material.occlusion_strength.into(),
        ))))?;
    pass.input_pin("ior")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(material.ior.into()))))?;
    pass.input_pin("thickness_factor")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(
            material.thickness_factor.into(),
        ))))?;
    pass.input_pin("attenuation_distance")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(
            material.attenuation_distance.into(),
        ))))?;
    pass.input_pin("transmission_factor")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(
            material.transmission_factor.into(),
        ))))?;
    pass.input_pin("pad0")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(0.0))))?;
    pass.declare_uniform_field("attenuation_color", MATERIAL_COLOR_ENCODING, None)?;
    let [red, green, blue] = material.attenuation_color;
    pass.input_pin("attenuation_color")?
        .connect(graph.add_node(DtnConstant::new(color_value_of_linear([
            red, green, blue, 1.0,
        ])?)))?;

    for (name, texture, pixels) in [
        (
            "base_color",
            &material.base_color_texture,
            FilePixels::Color,
        ),
        (
            "metallic_roughness",
            &material.metallic_roughness_texture,
            FilePixels::Vector4,
        ),
        (
            "normal",
            &material.normal_texture,
            FilePixels::MappedDirections(CoordinateSpace::Tangent),
        ),
        ("emissive", &material.emissive_texture, FilePixels::Color),
        (
            "occlusion",
            &material.occlusion_texture,
            FilePixels::Normalized,
        ),
    ] {
        let (image, sampler) = match texture {
            Some(texture) => (
                texture_images.image_of(graph, texture, pixels)?,
                // A model texture is minified across a whole mesh, so it wants
                // the mip chain and anisotropy at grazing angles.
                graph.add_node(DtnConstantSampler::new(
                    texture.magnification,
                    texture.mipmap_mode,
                    MODEL_TEXTURE_ANISOTROPY,
                    SamplerAddressModes {
                        u: texture.address_mode_u,
                        v: texture.address_mode_v,
                        ..Default::default()
                    },
                )),
            ),
            None => (
                flat_fallback_image(graph, render_size, pixels)?,
                // A flat fallback is one colour - filtering it is pointless.
                graph.add_node(DtnConstantSampler::new(
                    SamplerFilter::Nearest,
                    MipmapMode::Off,
                    NO_ANISOTROPY,
                    SamplerAddressModes::default(),
                )),
            ),
        };
        pass.input_pin(&format!("t_{name}"))?.connect(image)?;
        pass.input_pin(&format!("s_{name}"))?.connect(sampler)?;
    }

    Ok(())
}

/// One image DataNode per texture of the scene and what its pixels are,
/// shared by every mesh and pass sampling it: each DataNode is a decode of its
/// own, and a mip chain of its own (`place_mip_chains` gives one per image
/// DataNode). A file read as two things - glTF packs occlusion into the
/// metallic-roughness map's red - is decoded once per reading.
#[derive(Default)]
struct TextureImages {
    images: Vec<(TextureSource, FilePixels, OutputPin<TypedAtConstruction>)>,
}

impl TextureImages {
    fn image_of(
        &mut self,
        graph: &mut IrGraph,
        texture: &TextureInfo,
        pixels: FilePixels,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        // The model parser shares one embedded texture's bytes, which `Arc`'s
        // `==` finds by pointer before comparing them.
        if let Some((_, _, image)) = self
            .images
            .iter()
            .find(|(source, read_as, _)| *source == texture.source && *read_as == pixels)
        {
            return Ok(image.clone());
        }
        let image = texture_image(graph, texture, pixels)?;
        self.images
            .push((texture.source.clone(), pixels, image.clone()));
        Ok(image)
    }
}

/// What a pass drawing a material accepts of its textures, and of the
/// `others` it samples: the base colour as `base_color` says, the emissive
/// colour in linear light, its alpha ignored, the normal map as tangent-space
/// directions, the occlusion as a number, and the metallic-roughness map as
/// the four numbers glTF packs in it.
fn material_texture_reads(base_color: Accepts, others: Vec<(String, Accepts)>) -> TextureReads {
    TextureReads::ByName(
        [
            ("t_base_color".to_owned(), base_color),
            ("t_emissive".to_owned(), linear_light_ignoring_alpha()),
            ("t_metallic_roughness".to_owned(), vectors()),
            ("t_normal".to_owned(), directions(CoordinateSpace::Tangent)),
            ("t_occlusion".to_owned(), numbers_in_zero_one()),
        ]
        .into_iter()
        .chain(others)
        .collect(),
    )
}

/// A colour in linear light, as light is lit and filtered: what the
/// environment, the composite and a base colour whose alpha is read are
/// read as.
fn linear_light() -> Accepts {
    linear_light_stored(AlphaEncoding::Straight, AlphaRemoval::default())
}

/// `linear_light` without alpha, a colour with alpha composited over black:
/// what the IBL maps and the albedo are read as.
fn linear_light_without_alpha() -> Accepts {
    linear_light_stored(
        AlphaEncoding::Opaque,
        AlphaRemoval::CompositeOver(Backdrop::BLACK),
    )
}

/// `linear_light` without alpha, a colour with alpha keeping its straight
/// colour: what glTF says to read ignoring alpha, an OPAQUE material's base
/// colour (whose alpha may be 0 where it was never meant to show) and the
/// emissive colour.
fn linear_light_ignoring_alpha() -> Accepts {
    linear_light_stored(AlphaEncoding::Opaque, AlphaRemoval::Drop)
}

fn linear_light_stored(alpha: AlphaEncoding, alpha_removal: AlphaRemoval) -> Accepts {
    Accepts::Color(ColorAccepts {
        color: Some(ColorParts {
            spaces: Part::List(vec![ColorSpace::LinearSrgb]),
            alphas: Part::List(vec![alpha]),
            widths: Part::List(vec![NormalizedWidth::F16, NormalizedWidth::F32]),
            range: AcceptedRange::Overshoot,
        }),
        radiance: Some(RadianceParts {
            alphas: Part::List(vec![alpha]),
            widths: Part::List(vec![FloatWidth::F16, FloatWidth::F32]),
        }),
        alpha_removal,
        radiance_to_color: RadianceToColor::default(),
    })
}

/// Directions in `space`, as floats: a normal mapped into 8 bits is
/// unmapped by the compiler, not by the shader.
fn directions(space: CoordinateSpace) -> Accepts {
    Accepts::List(
        [FloatWidth::F16, FloatWidth::F32]
            .into_iter()
            .map(|width| Encoding::Direction3D {
                storage: DirectionStorage::Float(width),
                space,
            })
            .collect(),
    )
}

/// A number in [0, 1] of any width: an occlusion, a metalness, a roughness.
fn numbers_in_zero_one() -> Accepts {
    Accepts::List(vec![
        Encoding::Normalized(NormalizedWidth::U8),
        Encoding::Normalized(NormalizedWidth::F16),
        Encoding::Normalized(NormalizedWidth::F32),
    ])
}

/// Four numbers per texel, nothing naming them apart (`FilePixels::Vector4`).
fn vectors() -> Accepts {
    Accepts::List(vec![
        Encoding::Vector4(FloatWidth::F16),
        Encoding::Vector4(FloatWidth::F32),
    ])
}

fn world_positions() -> Accepts {
    Accepts::only(WORLD_POSITION_ENCODING)
}

/// A fresh target of `size` for an IBL pass to write: its storage texture
/// says no more than its format, so the colour it holds is declared here.
fn ibl_target(
    graph: &mut IrGraph,
    size: OutputPin<DtyImageSize>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut target = DtnUninitializedImage::new(IBL_ENCODING)?;
    target.size.connect(size);
    Ok(graph.add_node(target))
}

/// Only the *bytes* differ between an external and an embedded texture; both go
/// through the same decode.
fn texture_image(
    graph: &mut IrGraph,
    texture: &TextureInfo,
    pixels: FilePixels,
) -> Result<OutputPin<TypedAtConstruction>> {
    match &texture.source {
        TextureSource::File(path) => {
            let mut image = DtnLoadImage::new();
            image.pixels = pixels;
            image
                .path
                .connect(graph.add_node(DtnConstant::new(PathValue::new(path))));
            graph.add_node(image)
        }
        TextureSource::InMemory(bytes) => {
            let mut decode = DtnDecodeImage::new();
            decode.pixels = pixels;
            decode
                .data
                .connect(graph.add_node(DtnEmbeddedFile::new(bytes.clone())));
            Ok(graph.add_node(decode))
        }
    }
}

/// What a material without a texture of `pixels` reads in its place, as
/// glTF says: white for a `Color`, a `Radiance` or a map of numbers (each
/// factor kept as it is), a normal pointing straight out of the surface.
fn flat_fallback_image(
    graph: &mut IrGraph,
    render_size: OutputPin<DtyImageSize>,
    pixels: FilePixels,
) -> Result<OutputPin<TypedAtConstruction>> {
    let (encoding, value) = match pixels {
        FilePixels::Color => {
            let mut flat = DtnFlatColorImage::new();
            flat.color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(1.0, 1.0, 1.0, 1.0))));
            flat.size.connect(render_size);
            return Ok(graph.add_node(flat).into_output_pin());
        }
        FilePixels::Radiance => (
            Encoding::Radiance {
                width: FloatWidth::F16,
                unit: RadianceUnit::Relative,
                alpha: AlphaEncoding::Straight,
            },
            graph
                .add_node(DtnConstant::new(RadianceValue::new(1.0, 1.0, 1.0, 1.0)))
                .into_output_pin(),
        ),
        FilePixels::MappedDirections(space) => (
            Encoding::Direction3D {
                storage: DirectionStorage::Float(FloatWidth::F16),
                space,
            },
            graph
                .add_node(DtnConstant::new(Direction3DValue(glam::DVec3::Z)))
                .into_output_pin(),
        ),
        FilePixels::Normalized => (
            Encoding::Normalized(NormalizedWidth::U8),
            graph
                .add_node(DtnConstant::new(NormalizedValue(1.0)))
                .into_output_pin(),
        ),
        FilePixels::Vector4 => (
            Encoding::Vector4(FloatWidth::F16),
            graph
                .add_node(DtnConstant::new(Vector4Value(glam::DVec4::ONE)))
                .into_output_pin(),
        ),
    };
    let mut flat = DtnFlatImage::new(encoding)?;
    flat.value.connect(value)?;
    flat.size.connect(render_size);
    Ok(graph.add_node(flat))
}

/// A material's colours, as a model file gives them: linear, the alpha
/// straight (the base colour's blended, or cut out; the attenuation colour,
/// which has none, at 1). Reflectances, in [0, 1].
const MATERIAL_COLOR_ENCODING: Encoding = Encoding::Color {
    storage: ColorStorage::float(FloatWidth::F32, ColorRange::InRange),
    space: ColorSpace::LinearSrgb,
    alpha: AlphaEncoding::Straight,
};

/// A direction in the scene's frame, as a direction value holds it: a light's,
/// a mesh's normals.
const WORLD_DIRECTION_ENCODING: Encoding = Encoding::Direction3D {
    storage: DirectionStorage::Float(FloatWidth::F32),
    space: CoordinateSpace::World,
};

/// A spot light's cone angles, in radians, as a model file gives them.
const CONE_ANGLE_ENCODING: Encoding = Encoding::Angle {
    width: FloatWidth::F32,
    unit: AngleUnit::Radians,
};

/// A colour of a model file, linear with straight alpha, as a colour value
/// holds it (`ColorValue::ENCODING`); its uniform field converts it back.
fn color_value_of_linear(channels: [f32; 4]) -> Result<ColorValue> {
    let linear = Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
        space: ColorSpace::LinearSrgb,
        alpha: AlphaEncoding::Straight,
    };
    let [red, green, blue, alpha] =
        TexelConversion::between(&linear, &ColorValue::ENCODING, ColorLosses::default())?
            .applied_to(channels)?;
    Ok(ColorValue::new(red, green, blue, alpha))
}

/// Declares what `gbuffer_vertex.wgsl` reads of a mesh: its normals, tangents
/// and bitangents, which a model's vertices hold in the scene's frame (the
/// importer bakes its transforms in).
// TODO(Slots) its positions too, once the length units are designed
// (`LengthUnit`).
fn declare_mesh_attributes(pass: &mut DtnMeshPass) -> Result<()> {
    for attribute in ["normal", "tangent", "bitangent"] {
        pass.declare_vertex_attribute(attribute, WORLD_DIRECTION_ENCODING)?;
    }
    Ok(())
}

/// Feeds the uniform-backed lights `generate_light_bindings` declares, each
/// field declared as what it holds.
fn connect_lights(
    graph: &mut IrGraph,
    pass: &mut (impl UniformFields + InputPinGroup),
    lights: &[LightData],
) -> Result<()> {
    for (i, light) in lights.iter().enumerate() {
        let position = format!("light_pos_{i}");
        let direction = format!("light_dir_{i}");
        let color = format!("light_color_{i}");
        pass.declare_uniform_field(&position, WORLD_POSITION_ENCODING, None)?;
        pass.declare_uniform_field(&direction, WORLD_DIRECTION_ENCODING, None)?;
        pass.declare_uniform_field(&color, RadianceValue::ENCODING, None)?;
        pass.input_pin(&format!("light_type_{i}"))?
            .connect(graph.add_node(DtnConstant::new(IntegerValue(light.light_type.into()))))?;
        pass.input_pin(&position)?
            .connect(graph.add_node(DtnConstant::new(Position3DValue(
                glam::Vec3::from_array(light.position).as_dvec3(),
            ))))?;
        pass.input_pin(&direction)?
            .connect(graph.add_node(DtnConstant::new(Direction3DValue(
                glam::Vec3::from_array(light.direction).as_dvec3(),
            ))))?;
        let [red, green, blue] = light.color;
        pass.input_pin(&color)?
            .connect(graph.add_node(DtnConstant::new(RadianceValue::new(red, green, blue, 1.0))))?;
        // TODO(Slots) a `Length`, once the length units are designed (`LengthUnit`).
        pass.input_pin(&format!("light_range_{i}"))?
            .connect(graph.add_node(DtnConstant::new(NumberValue(light.range.into()))))?;
        for (name, radians) in [
            (format!("light_inner_cone_{i}"), light.inner_cone_angle),
            (format!("light_outer_cone_{i}"), light.outer_cone_angle),
        ] {
            pass.declare_uniform_field(&name, CONE_ANGLE_ENCODING, None)?;
            pass.input_pin(&name)?
                .connect(graph.add_node(DtnConstant::new(AngleValue(radians.into()))))?;
        }
    }
    Ok(())
}
