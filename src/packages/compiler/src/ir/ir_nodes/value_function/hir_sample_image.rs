use super::ValueFunctionType;
use crate::gpu_helpers::{ImageFilter, sampler_name};
use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode, argument_name};
use crate::pin::{InputPin, IntoOutputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use crate::uniform_field::shader_type_of;
use runtime::gpu::bilinear_filter::bilinear_filter_wgsl;
use runtime::gpu::shader_type::ShaderType;
use slots::{AcceptedEncodings, AlphaEncoding, Encoding, Form, GridShape};
use utils::{Result, internal_error, unsupported_error};

/// A sampler ValueFunction: the image wired into `image`, read at the point it is called at,
/// filtered between its texels as `filter` says and clamped to its edges. A 2D grid spans the
/// scene frame as the image being rendered does (`uv_from_scene`, as `HirImagePixels` places its
/// pixels); a 1D grid, a row of texels, spans its parameter's [0, 1]. Like `HirValueFunction`,
/// its consumer composes it into its own shader, the image a texture it binds; nothing lowers it.
/// What a `HirBake` outputs, and what reads an image wired into a function's input
/// (`327-The Bake as One Mechanism.md`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirSampleImage {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
    pub(crate) filter: ImageFilter,
    pub(crate) grid: GridShape,
    function_type: ValueFunctionType,
}

impl HirSampleImage {
    /// Samples the image `image` outputs as a function of `function_type`: of one parameter, whose
    /// ValueType has a grid (`ValueType::grid_shape`), returning what the image holds in the
    /// encoding of `function_type`.
    pub fn new(
        image: impl IntoOutputPin,
        function_type: ValueFunctionType,
        filter: ImageFilter,
    ) -> Result<Self> {
        let grid = grid_of(&function_type)?;
        let image = image.into_output_pin();
        let image_type = image.pin_type();
        if !image_type.as_data().is_some_and(|data| data.is_image()) {
            return Err(internal_error!(
                "sampling a {image_type}, which is no image"
            ));
        }
        // What it reads is converted where its consumer binds the image, to what its sample
        // reads (`FunctionShader`).
        let mut image_pin =
            InputPin::new_typed("image", image_type).with_accepts(AcceptedEncodings::Any);
        image_pin.connect(image)?;
        Ok(Self {
            label: None,
            image: image_pin,
            filter,
            grid,
            function_type,
        })
    }

    pub fn function_type(&self) -> &ValueFunctionType {
        &self.function_type
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("function", self.pin_type())]
    }
}

/// The grid an image read as a function of `function_type` is laid on: its one parameter's.
pub(crate) fn grid_of(function_type: &ValueFunctionType) -> Result<GridShape> {
    match &function_type.form {
        Form::Function { parameters } => match parameters.as_slice() {
            [only] => only.value_type.grid_shape(),
            _ => Err(unsupported_error!(
                "an image read as a {}, a function of several parameters",
                function_type.pin_type()
            )),
        },
        Form::Value | Form::List => Err(unsupported_error!(
            "an image read as a {}, a function of no parameter",
            function_type.pin_type()
        )),
    }
}

impl DynOutputNode for HirSampleImage {
    fn pin_type(&self) -> PinType {
        self.function_type.pin_type()
    }
}

impl TypedHirNode for HirSampleImage {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirSampleImage {
    fn into_node(self) -> IrNode {
        IrNode::SampleImage(Box::new(self))
    }
}

/// `encoding`, its alpha premultiplied where it is straight: what an image is filtered in, so a
/// transparent texel's colour, which it does not show, bleeds into no neighbour.
pub(crate) fn premultiplied(encoding: Encoding) -> Encoding {
    match encoding {
        Encoding::Color {
            transfer,
            range,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Color {
            transfer,
            range,
            alpha: AlphaEncoding::Premultiplied,
        },
        Encoding::Radiance {
            unit,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Radiance {
            unit,
            alpha: AlphaEncoding::Premultiplied,
        },
        encoding => encoding,
    }
}

/// The body of a function of the point `argument_0` reading the texture `texture` there, laid on
/// `grid` (see [`HirSampleImage`]), filtered as `filter` says, clamped to its edges, in
/// premultiplied light, and returning it in `encoding`: what the texture holds, premultiplied for
/// a hardware sampler (`ImageFilter`).
pub(crate) fn sample_body_wgsl(
    texture: &str,
    filter: ImageFilter,
    grid: GridShape,
    encoding: &Encoding,
) -> Result<String> {
    let point = argument_name(0);
    let shader_type = shader_type_of(encoding)?;
    let is_straight_colour =
        shader_type == ShaderType::Vec4F32 && encoding.alpha() == Some(AlphaEncoding::Straight);
    let filtered = match filter {
        ImageFilter::Hardware => format!(
            "    let filtered = textureSampleLevel({texture}, {}, uv, 0.0);\n",
            sampler_name(texture)
        ),
        ImageFilter::ByHand if is_straight_colour => {
            bilinear_filter_wgsl(texture, "uv", "0", |texel| {
                format!("vec4<f32>({texel}.rgb * {texel}.a, {texel}.a)")
            })
        }
        ImageFilter::ByHand => bilinear_filter_wgsl(texture, "uv", "0", str::to_owned),
    };
    let result = if is_straight_colour {
        // A fully transparent colour stays transparent black.
        "vec4<f32>(filtered.rgb / max(filtered.a, 1e-20), filtered.a)".to_owned()
    } else {
        let Some(components) = texel_components(encoding) else {
            return Err(unsupported_error!(
                "reading an image of `{}`s",
                shader_type.wgsl()
            ));
        };
        format!("filtered{components}")
    };
    // TODO(Compiler) a 1D grid spans the region its bake covers (step 6b), not [0, 1].
    let uv = match grid {
        GridShape::Texture2D => format!(
            "let size = vec2<f32>(textureDimensions({texture}));\n    let uv = uv_from_scene({point}, size);"
        ),
        GridShape::Texture1D => format!("let uv = vec2<f32>({point}, 0.5);"),
    };
    Ok(format!("{uv}\n{filtered}    return {result};"))
}

/// The components of a filtered texel a function of `encoding` reads, as a swizzle; `None` for
/// an encoding no `texture_2d<f32>` gives: integers, booleans, matrices.
fn texel_components(encoding: &Encoding) -> Option<&'static str> {
    match shader_type_of(encoding).ok()? {
        ShaderType::Vec4F32 => Some(""),
        ShaderType::Vec3F32 => Some(".xyz"),
        ShaderType::Vec2F32 => Some(".xy"),
        ShaderType::F32 => Some(".x"),
        ShaderType::I32
        | ShaderType::U32
        | ShaderType::Vec2I32
        | ShaderType::Vec3I32
        | ShaderType::Vec4I32
        | ShaderType::Vec2U32
        | ShaderType::Vec3U32
        | ShaderType::Vec4U32
        | ShaderType::Mat3F32
        | ShaderType::Mat4F32 => None,
    }
}

/// Whether a function of `encoding` reads an image sampled into it: what a `texture_2d<f32>`
/// gives.
pub(crate) fn reads_images_of(encoding: &Encoding) -> bool {
    texel_components(encoding).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_helpers::HirBake;
    use crate::hir_graph::HirGraph;
    use crate::ir::HirValueFunction;
    use crate::pin::InputPinGroup;
    use crate::test_utils::compile_blocking;
    use crate::wgsl_composer::CodeEnvironment;
    use slots::{InputKind, Parameter, Parameters, SlotId, ValueType};

    const COLOR: Encoding = Encoding::linear_color(AlphaEncoding::Premultiplied);

    fn of(encoding: Encoding, parameter: ValueType) -> ValueFunctionType {
        ValueFunctionType {
            encoding,
            form: Form::Function {
                parameters: Parameters::new(vec![Parameter {
                    id: "t".into(),
                    value_type: parameter,
                }])
                .unwrap(),
            },
        }
    }

    /// A colour of a position, red fading to the right.
    fn gradient() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return vec4f(position.x, 0.0, 0.0, 1.0); }",
            "main",
            ValueFunctionType {
                encoding: COLOR,
                form: Form::IMAGE,
            },
            vec![],
            CodeEnvironment::none(),
        )
        .unwrap()
    }

    /// An image baked, sampled back as a function, and a function calling it baked: each filter
    /// composes into the consumer's shader.
    #[test]
    fn a_sampled_image_composes_with_each_filter() {
        for filter in [ImageFilter::ByHand, ImageFilter::Hardware] {
            let mut graph = HirGraph::new();
            let gradient = graph.add_node(gradient());
            let image = {
                let mut bake = HirBake::new(gradient_type()).unwrap();
                bake.function.connect(gradient).unwrap();
                graph.add_node(bake).image
            };
            let sampled =
                graph.add_node(HirSampleImage::new(image, gradient_type(), filter).unwrap());
            let darkened = {
                let mut darken = HirValueFunction::new(
                    "fn main(position: vec2f) -> vec4f { return color(position) * 0.5; }",
                    "main",
                    gradient_type(),
                    vec![(
                        SlotId::new("color").unwrap(),
                        gradient_type(),
                        InputKind::Ordinary,
                    )],
                    CodeEnvironment::none(),
                )
                .unwrap();
                darken.input_pin("color").unwrap().connect(sampled).unwrap();
                graph.add_node(darken)
            };
            let baked = {
                let mut bake = HirBake::new(gradient_type()).unwrap();
                bake.function.connect(darkened).unwrap();
                graph.add_node(bake).image
            };
            graph.set_output(baked);
            let compiled = compile_blocking(Box::new(graph));
            assert!(compiled.is_ok(), "{filter:?}: {:?}", compiled.err());
        }
    }

    fn gradient_type() -> ValueFunctionType {
        ValueFunctionType {
            encoding: COLOR,
            form: Form::IMAGE,
        }
    }

    #[test]
    fn an_image_is_sampled_only_as_a_function_of_a_parameter_with_a_grid() {
        assert_eq!(
            grid_of(&of(COLOR, ValueType::Position2D)).unwrap(),
            GridShape::Texture2D
        );
        assert_eq!(
            grid_of(&of(COLOR, ValueType::Number)).unwrap(),
            GridShape::Texture1D
        );
        assert!(grid_of(&of(COLOR, ValueType::Text)).is_err());
        let single = ValueFunctionType {
            encoding: COLOR,
            form: Form::Value,
        };
        assert!(grid_of(&single).is_err());
    }
}
