use super::function_shader::{FunctionShader, UNIFORM_BLOCK, UNIFORM_STRUCT};
use super::{HirFullscreenPass, HirInitialColorAttachment, TextureReads, UniformFields};
use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use runtime::gpu::shader_type::ShaderType;
use runtime::texture_format_of;
use runtime::operations::prelude::{DataType, DtyImageSize};
use slots::prelude::ColorValue;
use slots::{AlphaEncoding, Encoding, Form, InheritedRole, LeafType, Role, SlotType, ValueType};
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// A ValueFunction of a `Position2D` made data: evaluated at the centre of each pixel of an image
/// of the render size, in the frame `HirParticleSprites` draws in - `y` from -1 at the bottom to
/// 1 at the top, `x` as far as the aspect ratio takes it - in the encoding it computes. A single
/// value wired in fills the image. See `307-ValueFunctions in the Compiler.md`.
// TODO(Compiler) the region and the resolution from the consumer's bounds and resolution source,
// a format per ValueType.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirBake {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    /// The size of the image, playing the render size.
    pub render_size: InputPin<DtyImageSize>,
    function_type: LeafType,
}

impl HirBake {
    /// Of a ValueFunction of `function_type`, a function of one `Position2D`.
    pub fn new(function_type: LeafType) -> Result<Self> {
        if !function_type.is_image() {
            return Err(internal_error!(
                "baking a {}, a function of no single position",
                SlotType::Leaf(function_type)
            ));
        }
        Ok(Self {
            label: None,
            function: InputPin::new_typed(
                "function",
                DataType::ValueFunction(function_type.clone()),
            ),
            render_size: InputPin::new("render_size")
                .with_role(Role::Inherited(InheritedRole::render_size())),
            function_type,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", self.data_type())]
    }
}

impl DynOutputNode for HirBake {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(self.function_type.clone()))
    }
}

impl TypedHirNode for HirBake {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let render_size = self.render_size.require_producer()?;
        let constant = FunctionValue {
            encoding: constant_encoding(*self.function_type.value_type())?,
            form: Form::IMAGE,
        };
        let (shader, values) = {
            let function = FunctionShader::of(graph, &self.function, &constant)?;
            let encoding = function.computes().encoding;
            let composed = function.compose(
                &[("width_in_pixels", "f32"), ("height_in_pixels", "f32")],
                |written, root| {
                    let inputs = written.prelude_item(UNIFORM_BLOCK)?;
                    let width = written.prelude_member(UNIFORM_STRUCT, "width_in_pixels")?;
                    let height = written.prelude_member(UNIFORM_STRUCT, "height_in_pixels")?;
                    fragment_wgsl(
                        &format!("vec2f({inputs}.{width}, {inputs}.{height})"),
                        root,
                        &encoding,
                    )
                },
            )?;
            let values = (function.values().iter())
                .map(|value| {
                    let field = composed.member(UNIFORM_STRUCT, &value.field)?.to_owned();
                    Ok((field, value.producer.clone(), value.encoding))
                })
                .collect::<Result<Vec<_>>>()?;
            let fields = ["width_in_pixels", "height_in_pixels"]
                .map(|field| composed.member(UNIFORM_STRUCT, field).map(str::to_owned));
            ((composed.wgsl, encoding, fields), values)
        };
        let (wgsl, encoding, [width_field, height_field]) = shader;
        let size = {
            let mut split = HirSplitImageSize::new();
            split.size.connect(render_size);
            graph.add_node(split)
        };
        let color_attachment = {
            let mut attachment = HirInitialColorAttachment::new(encoding)?;
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            graph.add_node(attachment)?
        };
        let mut pass =
            HirFullscreenPass::new(&wgsl, texture_format_of(&encoding)?, TextureReads::NONE)?;
        pass.label = self.label.or(Some("Bake".to_owned()));
        pass.color_attachment.connect(color_attachment);
        pass.input_pin(&width_field?)?.connect(size.width)?;
        pass.input_pin(&height_field?)?.connect(size.height)?;
        for (field, producer, encoding) in values {
            pass.declare_uniform_field(&field, encoding, None)?;
            pass.input_pin(&field)?.connect(producer)?;
        }
        graph.add_node(pass)
    }
}

/// The encoding a single value baked as an image of `kind` is read in.
fn constant_encoding(kind: ValueType) -> Result<Encoding> {
    match kind {
        ValueType::Color => Ok(Encoding::linear_float_color(AlphaEncoding::Premultiplied)),
        kind => Err(unsupported_error!("baking a {kind:?}")),
    }
}

/// The fragment stage: `root` evaluated at the pixel's position, the image `size` in pixels.
fn fragment_wgsl(size: &str, root: &str, encoding: &Encoding) -> Result<String> {
    let output = (ShaderType::of(encoding).map(ShaderType::wgsl))
        .with_internal_context(|| format!("no WGSL type holds a {encoding:?}"))?;
    Ok(format!(
        r"
@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) {output} {{
    let size = {size};
    let position = vec2f(2.0 * pixel.x - size.x, size.y - 2.0 * pixel.y) / size.y;
    return {root}(position);
}}
"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::test_utils::compile_root_blocking;
    use slots::prelude::NumberValue;
    use slots::{FloatWidth, SlotId};

    const COLOR: Encoding = Encoding::linear_float_color(AlphaEncoding::Premultiplied);

    fn of_a_position(encoding: Encoding) -> FunctionValue {
        FunctionValue {
            encoding,
            form: Form::IMAGE,
        }
    }

    fn number() -> FunctionValue {
        FunctionValue {
            encoding: Encoding::Number(FloatWidth::F32),
            form: Form::Value,
        }
    }

    /// 0 at the centre, 1 at `radius`.
    fn radial_gradient() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(p: vec2f) -> f32 { return length(p) / radius(); }",
            of_a_position(Encoding::Number(FloatWidth::F32)),
            vec![(SlotId::new("radius").unwrap(), number())],
        )
        .unwrap()
    }

    fn color_map() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(p: vec2f) -> vec4f { let t = clamp(gradient(p), 0.0, 1.0); return vec4f(t, 1.0 - t, 0.5, 1.0); }",
            of_a_position(COLOR),
            vec![(
                SlotId::new("gradient").unwrap(),
                of_a_position(Encoding::Number(FloatWidth::F32)),
            )],
        )
        .unwrap()
    }

    fn compiles(graph: HirGraph) {
        let compiled = compile_root_blocking(Box::new(graph));
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }

    /// Baked at its root (`fitted_to_render_size`).
    #[test]
    fn a_function_calling_another_compiles() {
        let mut graph = HirGraph::new();
        let radius = graph.add_node(HirConstant::new(NumberValue(0.5)));
        let gradient = {
            let mut gradient = radial_gradient();
            gradient.input_pin("radius").unwrap().connect(radius).unwrap();
            graph.add_node(gradient)
        };
        let color_map = {
            let mut map = color_map();
            map.input_pin("gradient").unwrap().connect(gradient).unwrap();
            graph.add_node(map)
        };
        graph.set_output(color_map);
        compiles(graph);
    }

    #[test]
    fn only_a_function_of_the_type_an_input_calls_connects() {
        let mut graph = HirGraph::new();
        let gradient = graph.add_node(radial_gradient());
        let colors = graph.add_node(color_map());
        let mut map = color_map();
        assert!(map.input_pin("gradient").unwrap().connect(colors).is_err());
        assert!(map.input_pin("gradient").unwrap().connect(gradient).is_ok());
    }

    #[test]
    fn a_function_reaches_no_pin_of_stored_data() {
        let mut graph = HirGraph::new();
        let colors = graph.add_node(color_map());
        let mut image = InputPin::new_typed("image", DataType::COLOR_IMAGE);
        assert!(image.connect(colors).is_err());
    }

    #[test]
    fn a_single_value_into_a_function_input_is_a_constant_function() {
        let mut graph = HirGraph::new();
        let transparent = graph.add_node(HirConstant::new(ColorValue::TRANSPARENT));
        let baked = {
            let mut bake = HirBake::new(of_a_position(COLOR).value_type()).unwrap();
            bake.function.connect(transparent).unwrap();
            graph.add_node(bake)
        };
        graph.set_output(baked);
        compiles(graph);
    }

    #[test]
    fn a_constant_function_into_a_function_input_ignores_its_arguments() {
        let mut graph = HirGraph::new();
        let red = graph.add_node(
            HirValueFunction::new(
                "fn main() -> vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }",
                FunctionValue {
                    encoding: COLOR,
                    form: Form::Value,
                },
                vec![],
            )
            .unwrap(),
        );
        let baked = {
            let mut bake = HirBake::new(of_a_position(COLOR).value_type()).unwrap();
            bake.function.connect(red).unwrap();
            graph.add_node(bake)
        };
        graph.set_output(baked);
        compiles(graph);
    }
}
