use super::function_shader::{FunctionShader, UNIFORM_STRUCT, UNIFORM_VARIABLE, UniformValue};
use super::{HirFullscreenPass, HirInitialColorAttachment, TextureReads, UniformFields};
use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::uniform_field::wgsl_type_of;
use runtime::operations::prelude::{DataType, DtyImageSize};
use runtime::texture_format_of;
use slots::prelude::ColorValue;
use slots::{AlphaEncoding, Encoding, InheritedRole, LeafType, Role, SlotType, ValueType};
use utils::{Result, internal_error, unsupported_error};

/// The uniform fields holding the image's size, in pixels.
const WIDTH_FIELD: &str = "width_in_pixels";
const HEIGHT_FIELD: &str = "height_in_pixels";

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
    /// Errors unless `function_type` is a function of one `Position2D`.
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
        let shader = BakeShader::of(graph, &self.function, &self.function_type)?;
        let size = {
            let mut size = HirSplitImageSize::new();
            size.size.connect(render_size);
            graph.add_node(size)
        };
        let color_attachment = {
            let mut attachment = HirInitialColorAttachment::new(shader.encoding)?;
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            graph.add_node(attachment)?
        };
        let mut pass = HirFullscreenPass::new(
            &shader.wgsl,
            texture_format_of(&shader.encoding)?,
            TextureReads::NONE,
        )?;
        pass.label = self.label.or(Some("Bake".to_owned()));
        pass.color_attachment.connect(color_attachment);
        pass.input_pin(&shader.width_field)?.connect(size.width)?;
        pass.input_pin(&shader.height_field)?.connect(size.height)?;
        for value in shader.uniform_values {
            pass.declare_uniform_field(&value.field, value.encoding, None)?;
            pass.input_pin(&value.field)?.connect(value.producer)?;
        }
        graph.add_node(pass)
    }
}

/// The fragment shader of a bake, and the names its pass's pins are found by.
struct BakeShader {
    wgsl: String,
    /// What it writes, each pixel.
    encoding: Encoding,
    width_field: String,
    height_field: String,
    /// Each named after its field in `wgsl`.
    uniform_values: Vec<UniformValue>,
}

impl BakeShader {
    /// Evaluating what is wired into `function`, a ValueFunction of `function_type`.
    fn of(
        graph: &IrGraph,
        function: &InputPin<TypedAtConstruction>,
        function_type: &LeafType,
    ) -> Result<Self> {
        let function = FunctionShader::of(graph, function, function_type.form(), || {
            constant_read_encoding(*function_type.value_type())
        })?;
        let encoding = function.encoding();
        let composed = function.compose(
            &[(WIDTH_FIELD, "f32"), (HEIGHT_FIELD, "f32")],
            |written, root| {
                let inputs = written.prelude_item(UNIFORM_VARIABLE)?;
                let width = written.prelude_member(UNIFORM_STRUCT, WIDTH_FIELD)?;
                let height = written.prelude_member(UNIFORM_STRUCT, HEIGHT_FIELD)?;
                fragment_wgsl(
                    &format!("vec2f({inputs}.{width}, {inputs}.{height})"),
                    root,
                    &encoding,
                )
            },
        )?;
        let uniform_values = (function.uniform_values().iter())
            .map(|value| {
                Ok(UniformValue {
                    field: composed.member(UNIFORM_STRUCT, &value.field)?.to_owned(),
                    ..value.clone()
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            width_field: composed.member(UNIFORM_STRUCT, WIDTH_FIELD)?.to_owned(),
            height_field: composed.member(UNIFORM_STRUCT, HEIGHT_FIELD)?.to_owned(),
            wgsl: composed.wgsl,
            encoding,
            uniform_values,
        })
    }
}

/// The encoding a single value baked as an image of `value_type` is read in.
fn constant_read_encoding(value_type: ValueType) -> Result<Encoding> {
    match value_type {
        ValueType::Color => Ok(Encoding::linear_float_color(AlphaEncoding::Premultiplied)),
        value_type => Err(unsupported_error!("baking a single {value_type:?}")),
    }
}

/// The fragment stage: `root` evaluated at the pixel's position, the image `size` in pixels.
fn fragment_wgsl(size: &str, root: &str, encoding: &Encoding) -> Result<String> {
    let output = wgsl_type_of(encoding)?;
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
    use crate::test_utils::{compile_blocking, compile_root_blocking};
    use slots::prelude::NumberValue;
    use slots::{FloatWidth, Form, SlotId};

    const COLOR: Encoding = Encoding::linear_float_color(AlphaEncoding::Premultiplied);

    fn of_a_position(encoding: Encoding) -> ValueFunctionType {
        ValueFunctionType {
            encoding,
            form: Form::IMAGE,
        }
    }

    fn number() -> ValueFunctionType {
        ValueFunctionType {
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
            gradient
                .input_pin("radius")
                .unwrap()
                .connect(radius)
                .unwrap();
            graph.add_node(gradient)
        };
        let color_map = {
            let mut map = color_map();
            map.input_pin("gradient")
                .unwrap()
                .connect(gradient)
                .unwrap();
            graph.add_node(map)
        };
        graph.set_output(color_map);
        compiles(graph);
    }

    /// Which the root does not fit yet: a driver asks for a colour.
    #[test]
    fn a_function_computing_a_number_is_baked() {
        let mut graph = HirGraph::new();
        let radius = graph.add_node(HirConstant::new(NumberValue(0.5)));
        let gradient = {
            let mut gradient = radial_gradient();
            gradient
                .input_pin("radius")
                .unwrap()
                .connect(radius)
                .unwrap();
            graph.add_node(gradient)
        };
        let baked = {
            let mut bake = HirBake::new(radial_gradient().computed_type().leaf_type()).unwrap();
            bake.function.connect(gradient).unwrap();
            graph.add_node(bake)
        };
        graph.set_output(baked);
        let compiled = compile_blocking(Box::new(graph));
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }

    /// Plugged as a subtype, but what it computes is not converted yet.
    #[test]
    fn a_function_computing_another_encoding_than_its_caller_reads_is_refused() {
        let mut graph = HirGraph::new();
        let straight = graph.add_node(
            HirValueFunction::new(
                "fn main(p: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 0.5); }",
                of_a_position(Encoding::linear_float_color(AlphaEncoding::Straight)),
                vec![],
            )
            .unwrap(),
        );
        let darkened = {
            let mut darken = HirValueFunction::new(
                "fn main(p: vec2f) -> vec4f { return color(p) * 0.5; }",
                of_a_position(COLOR),
                vec![(SlotId::new("color").unwrap(), of_a_position(COLOR))],
            )
            .unwrap();
            darken
                .input_pin("color")
                .unwrap()
                .connect(straight)
                .unwrap();
            graph.add_node(darken)
        };
        graph.set_output(darkened);
        assert!(compile_root_blocking(Box::new(graph)).is_err());
    }

    #[test]
    fn a_root_function_of_no_position_is_refused() {
        let mut graph = HirGraph::new();
        let half = graph.add_node(
            HirValueFunction::new("fn main() -> f32 { return 0.5; }", number(), vec![]).unwrap(),
        );
        graph.set_output(half);
        assert!(compile_root_blocking(Box::new(graph)).is_err());
    }

    #[test]
    fn a_function_whose_main_takes_other_arguments_than_its_type_is_refused() {
        let function = HirValueFunction::new(
            "fn main(p: vec2f, q: vec2f) -> f32 { return 0.5; }",
            of_a_position(Encoding::Number(FloatWidth::F32)),
            vec![],
        );
        assert!(function.is_err());
    }

    #[test]
    fn a_function_calling_an_input_it_does_not_declare_is_refused() {
        let function = HirValueFunction::new(
            "fn main(p: vec2f) -> f32 { return radius(); }",
            of_a_position(Encoding::Number(FloatWidth::F32)),
            vec![],
        );
        assert!(function.is_err());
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
            let mut bake = HirBake::new(of_a_position(COLOR).leaf_type()).unwrap();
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
                ValueFunctionType {
                    encoding: COLOR,
                    form: Form::Value,
                },
                vec![],
            )
            .unwrap(),
        );
        let baked = {
            let mut bake = HirBake::new(of_a_position(COLOR).leaf_type()).unwrap();
            bake.function.connect(red).unwrap();
            graph.add_node(bake)
        };
        graph.set_output(baked);
        compiles(graph);
    }
}
