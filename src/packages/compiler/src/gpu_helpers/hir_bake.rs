use super::function_pass::FunctionPass;
use super::function_shader::{encoding_read_as, fragment_footprint_wgsl};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::uniform_field::wgsl_type_of;
use runtime::operations::prelude::{DataType, DtyImageSize};
use slots::{Encoding, Form, InheritedRole, SlotType, ValueType};
use utils::{OptionExt, Result, unsupported_error};

/// A ValueFunction of a `Position2D` made data: evaluated at the centre of each pixel of an image
/// of the render size, in the frame `HirParticleSprites` draws in - `y` from -1 at the bottom to
/// 1 at the top, `x` as far as the aspect ratio takes it - in the encoding of its type, which what
/// it computes is converted to. A single value or a constant function wired in fills the image.
/// See `307-ValueFunctions in the Compiler.md`.
// TODO(Compiler) the region and the resolution from the consumer's bounds and resolution source,
// a format per ValueType.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirBake {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    /// The size of the image, playing the render size.
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    function_type: ValueFunctionType,
}

impl HirBake {
    /// Errors unless `function_type` is a function of one `Position2D`, or a constant one, which
    /// fills the image.
    pub fn new(function_type: ValueFunctionType) -> Result<Self> {
        let function_type = match function_type.form {
            Form::Value => ValueFunctionType {
                form: Form::IMAGE,
                ..function_type
            },
            Form::Function { .. } | Form::List => function_type,
        };
        if !function_type.leaf_type().is_image() {
            return Err(unsupported_error!(
                "baking a {}, a function of no single position",
                PinType::ValueFunction(function_type)
            ));
        }
        Ok(hir_bake_with_pins!({
            label: None,
            function: InputPin::new_typed("function", function_type.pin_type()),
            function_type,
        }))
    }

    /// The bake of a ValueFunction of `function` into the image a pin of `reader` reads, of the
    /// ValueType `baked_value_type` decides: a shape drawn, as a colour. An internal error where
    /// it is baked into none, which `PinType::connection_into` refuses.
    pub fn read_by(function: &ValueFunctionType, reader: &DataType) -> Result<Self> {
        let value_type = baked_value_type(function, reader).with_internal_context(|| {
            format!(
                "a {reader} reads images, which a {} bakes into none",
                function.pin_type()
            )
        })?;
        Self::reading(function, value_type)
    }

    /// A bake of what a ValueFunction of `function` gives read as images of `value_type`: in its
    /// own encoding when it computes that ValueType, else as the step between the two gives it
    /// (`function_shader::encoding_read_as`: a shape drawn as a colour). Errs as [`Self::new`]
    /// does, and on a ValueType no shader reads it as.
    fn reading(function: &ValueFunctionType, value_type: ValueType) -> Result<Self> {
        Self::new(ValueFunctionType {
            encoding: encoding_read_as(&function.encoding, value_type)?,
            form: function.form.clone(),
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", self.data_type())]
    }
}

impl DataOutputNode for HirBake {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(self.function_type.leaf_type()))
    }
}

impl TypedHirNode for HirBake {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let encoding = self.function_type.encoding;
        let pass = FunctionPass {
            function: &self.function,
            function_type: &self.function_type,
            encoding,
            render_size: &self.render_size,
            vector_fields: Vec::new(),
            label: self.label.unwrap_or_else(|| "Bake".to_owned()),
        };
        pass.add_to(graph, |names| {
            fragment_wgsl(
                &names.size,
                &fragment_footprint_wgsl(names.written, "position")?,
                names.root,
                &encoding,
            )
        })
    }
}

/// The fragment stage: `root` evaluated at the pixel's position, the image `size` in pixels, the
/// footprint set by `set_footprint` from that position first.
fn fragment_wgsl(
    size: &str,
    set_footprint: &str,
    root: &str,
    encoding: &Encoding,
) -> Result<String> {
    let output = wgsl_type_of(encoding)?;
    Ok(format!(
        r"
@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) {output} {{
    let size = {size};
    let position = vec2f(2.0 * pixel.x - size.x, size.y - 2.0 * pixel.y) / size.y;
    {set_footprint}
    return {root}(position);
}}
"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::rendered_output_type;
    use crate::test_utils::{compile_blocking, compile_root_blocking};
    use crate::wgsl_composer::CodeEnvironment;
    use slots::prelude::{ColorValue, NumberValue};
    use slots::{AlphaEncoding, ChannelWidth, FloatWidth, Form, InputKind, SlotId, ValueType};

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
            "fn main(position: vec2f) -> f32 { return length(position) / radius(); }",
            "main",
            of_a_position(Encoding::Number(FloatWidth::F32)),
            vec![(
                SlotId::new("radius").unwrap(),
                number(),
                InputKind::Ordinary,
            )],
            CodeEnvironment::none(),
        )
        .unwrap()
    }

    fn color_map() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { let t = clamp(gradient(position), 0.0, 1.0); return vec4f(t, 1.0 - t, 0.5, 1.0); }",
            "main",
            of_a_position(COLOR),
            vec![(
                SlotId::new("gradient").unwrap(),
                of_a_position(Encoding::Number(FloatWidth::F32)),
                InputKind::Ordinary,
            )],
            CodeEnvironment::none(),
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
            let mut bake = HirBake::new(radial_gradient().computed_type().clone()).unwrap();
            bake.function.connect(gradient).unwrap();
            graph.add_node(bake)
        };
        graph.set_output(baked);
        let compiled = compile_blocking(Box::new(graph));
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }

    /// In the encoding of its own type, which the root does not fit yet: a driver asks for a
    /// colour.
    #[test]
    fn a_single_number_is_baked_as_a_number() {
        let mut graph = HirGraph::new();
        let half = graph.add_node(HirConstant::new(NumberValue(0.5)));
        let baked = {
            let mut bake = HirBake::new(of_a_position(Encoding::Number(FloatWidth::F32))).unwrap();
            bake.function.connect(half).unwrap();
            graph.add_node(bake)
        };
        assert_eq!(
            baked.pin_type().as_data_slot(),
            Some(&SlotType::image(ValueType::Number))
        );
        graph.set_output(baked);
        let compiled = compile_blocking(Box::new(graph));
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }

    /// A colour with straight alpha read by a function of premultiplied ones.
    #[test]
    fn a_function_computing_another_encoding_than_its_caller_reads_is_converted() {
        let mut graph = HirGraph::new();
        let straight = graph.add_node(
            HirValueFunction::new(
                "fn main(position: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 0.5); }",
                "main",
                of_a_position(Encoding::linear_float_color(AlphaEncoding::Straight)),
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        let darkened = {
            let mut darken = HirValueFunction::new(
                "fn main(position: vec2f) -> vec4f { return color(position) * 0.5; }",
                "main",
                of_a_position(COLOR),
                vec![(
                    SlotId::new("color").unwrap(),
                    of_a_position(COLOR),
                    InputKind::Ordinary,
                )],
                CodeEnvironment::none(),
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
        let compiled = compile_root_blocking(Box::new(graph));
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }

    /// A disk of radius 0.5: negative inside.
    fn disk() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
            "main",
            of_a_position(Encoding::SignedDistance(FloatWidth::F32)),
            vec![],
            CodeEnvironment::none(),
        )
        .unwrap()
    }

    /// Wired into a function reading a colour, a shape is drawn where it is composed.
    #[test]
    fn a_shape_read_as_a_colour_is_drawn() {
        let mut graph = HirGraph::new();
        let disk = graph.add_node(disk());
        let darkened = {
            let mut darken = HirValueFunction::new(
                "fn main(position: vec2f) -> vec4f { return color(position) * 0.5; }",
                "main",
                of_a_position(COLOR),
                vec![(
                    SlotId::new("color").unwrap(),
                    of_a_position(COLOR),
                    InputKind::Ordinary,
                )],
                CodeEnvironment::none(),
            )
            .unwrap();
            darken.input_pin("color").unwrap().connect(disk).unwrap();
            graph.add_node(darken)
        };
        graph.set_output(darkened);
        compiles(graph);
    }

    /// A shape at the root is shown drawn, as a colour.
    #[test]
    fn a_shape_at_the_root_is_drawn() {
        let mut graph = HirGraph::new();
        let disk = graph.add_node(disk());
        graph.set_output(disk);
        let spec = &graph.output_pin_specs()[0];
        let rendered = rendered_output_type(spec).unwrap();
        assert_eq!(
            rendered
                .as_slot()
                .and_then(SlotType::as_leaf)
                .map(|leaf| *leaf.value_type()),
            Some(ValueType::Color)
        );
        compiles(graph);
    }

    /// 1 inside a disk of radius 0.5, fading to 0 at radius 1.
    fn opacity() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(position: vec2f) -> f32 { return clamp(2.0 - 2.0 * length(position), 0.0, 1.0); }",
            "main",
            of_a_position(Encoding::Opacity(ChannelWidth::F32)),
            vec![],
            CodeEnvironment::none(),
        )
        .unwrap()
    }

    /// An opacity read as a colour is white at that alpha, computed premultiplied, then converted
    /// into the encoding its reader declares, straight or premultiplied alike.
    #[test]
    fn an_opacity_read_as_a_colour_is_white_at_its_alpha() {
        assert_eq!(
            encoding_read_as(&Encoding::Opacity(ChannelWidth::F32), ValueType::Color).unwrap(),
            COLOR,
            "`vec4f(alpha)`, not an opaque grey"
        );
        for alpha in [AlphaEncoding::Premultiplied, AlphaEncoding::Straight] {
            let read = Encoding::linear_float_color(alpha);
            let mut graph = HirGraph::new();
            let opacity = graph.add_node(opacity());
            let darkened = {
                let mut darken = HirValueFunction::new(
                    "fn main(position: vec2f) -> vec4f { return color(position) * 0.5; }",
                    "main",
                    of_a_position(read),
                    vec![(
                        SlotId::new("color").unwrap(),
                        of_a_position(read),
                        InputKind::Ordinary,
                    )],
                    CodeEnvironment::none(),
                )
                .unwrap();
                darken.input_pin("color").unwrap().connect(opacity).unwrap();
                graph.add_node(darken)
            };
            graph.set_output(darkened);
            compiles(graph);
        }
    }

    /// An opacity at the root is shown as a colour, white at that alpha.
    #[test]
    fn an_opacity_at_the_root_is_shown_white() {
        let mut graph = HirGraph::new();
        let opacity = graph.add_node(opacity());
        graph.set_output(opacity);
        let spec = &graph.output_pin_specs()[0];
        let rendered = rendered_output_type(spec).unwrap();
        assert_eq!(
            rendered
                .as_slot()
                .and_then(SlotType::as_leaf)
                .map(|leaf| *leaf.value_type()),
            Some(ValueType::Color)
        );
        compiles(graph);
    }

    #[test]
    fn a_constant_function_at_the_root_fills_the_image() {
        let mut graph = HirGraph::new();
        let red = graph.add_node(
            HirValueFunction::new(
                "fn main() -> vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }",
                "main",
                ValueFunctionType {
                    encoding: COLOR,
                    form: Form::Value,
                },
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        graph.set_output(red);
        compiles(graph);
    }

    /// No image shows a number, so the root refuses one computed by a function, rather than
    /// baking an image of numbers no display reads.
    #[test]
    fn a_number_function_at_the_root_is_refused() {
        let mut graph = HirGraph::new();
        let half = graph.add_node(
            HirValueFunction::new(
                "fn main() -> f32 { return 0.5; }",
                "main",
                ValueFunctionType {
                    encoding: Encoding::Number(FloatWidth::F32),
                    form: Form::Value,
                },
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        graph.set_output(half);
        assert!(rendered_output_type(&graph.output_pin_specs()[0]).is_err());
    }

    /// A function of `wgsl`, computing a number of a position, read by nothing.
    fn number_of_a_position(wgsl: &str) -> HirValueFunction {
        HirValueFunction::new(
            wgsl,
            "main",
            of_a_position(Encoding::Number(FloatWidth::F32)),
            vec![],
            CodeEnvironment::none(),
        )
        .unwrap()
    }

    #[test]
    fn a_function_whose_main_takes_other_arguments_than_its_type_is_refused() {
        let function = number_of_a_position("fn main(p: vec2f, q: vec2f) -> f32 { return 0.5; }");
        assert!(function.verify().is_err());
        let of_a_point_in_3d = number_of_a_position("fn main(p: vec3f) -> f32 { return 0.5; }");
        assert!(of_a_point_in_3d.verify().is_err());
    }

    #[test]
    fn a_function_returning_another_type_than_it_computes_is_refused() {
        let function =
            number_of_a_position("fn main(position: vec2f) -> vec4f { return vec4f(0.5); }");
        assert!(function.verify().is_err());
    }

    #[test]
    fn a_function_calling_an_input_it_does_not_declare_is_refused() {
        let function = number_of_a_position("fn main(position: vec2f) -> f32 { return radius(); }");
        assert!(function.verify().is_err());
    }

    /// Made unverified, a function of the wrong signature is refused by the compile composing it.
    #[test]
    fn a_function_of_the_wrong_signature_does_not_compile() {
        let mut graph = HirGraph::new();
        let red = graph.add_node(
            HirValueFunction::new(
                "fn main() -> f32 { return 1.0; }",
                "main",
                ValueFunctionType {
                    encoding: COLOR,
                    form: Form::Value,
                },
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        graph.set_output(red);
        assert!(compile_root_blocking(Box::new(graph)).is_err());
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

    /// Only an image is baked from it (`HirGraph::add_node`).
    #[test]
    fn a_function_reaches_no_single_value_of_stored_data() {
        let mut graph = HirGraph::new();
        let colors = graph.add_node(color_map());
        let mut color = InputPin::new_typed("color", DataType::COLOR);
        assert!(color.connect(colors).is_err());
    }

    #[test]
    fn a_single_value_into_a_function_input_is_a_constant_function() {
        let mut graph = HirGraph::new();
        let transparent = graph.add_node(HirConstant::new(ColorValue::TRANSPARENT));
        let baked = {
            let mut bake = HirBake::new(of_a_position(COLOR)).unwrap();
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
                "main",
                ValueFunctionType {
                    encoding: COLOR,
                    form: Form::Value,
                },
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        let baked = {
            let mut bake = HirBake::new(of_a_position(COLOR)).unwrap();
            bake.function.connect(red).unwrap();
            graph.add_node(bake)
        };
        graph.set_output(baked);
        compiles(graph);
    }
}
