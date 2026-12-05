use super::function_shader::{
    FunctionShader, ImageFilter, LeafBinding, LeafBindingKind, UNIFORM_STRUCT, UNIFORM_VARIABLE,
    encoding_read_as, fragment_footprint_wgsl, linear_sampler,
};
use super::{HirFullscreenPass, HirInitialColorAttachment, TextureReads, UniformFields};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{ComposedShader, WrittenNames};
use runtime::operations::prelude::{DataType, DtyImageSize};
use runtime::texture_format_of;
use slots::prelude::ColorValue;
use slots::{Encoding, Form, InheritedRole, Role, SlotType, ValueType};
use utils::{OptionExt, Result, unsupported_error};

/// The uniform fields holding the image's size, in pixels.
const WIDTH_FIELD: &str = "width_in_pixels";
const HEIGHT_FIELD: &str = "height_in_pixels";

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
        Ok(Self {
            label: None,
            function: InputPin::new_typed(
                "function",
                PinType::ValueFunction(function_type.clone()),
            ),
            render_size: InputPin::new("render_size")
                .with_role(Role::Inherited(InheritedRole::render_size())),
            function_type,
        })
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
        let render_size = self.render_size.require_producer()?;
        let function = FunctionShader::of(
            graph,
            &self.function,
            &self.function_type,
            ImageFilter::default(),
        )?;
        let encoding = self.function_type.encoding;
        let composed = compose_with_size(&function, &[], |written, size, root| {
            fragment_wgsl(
                size,
                &fragment_footprint_wgsl(written, "position")?,
                root,
                &encoding,
            )
        })?;
        let pass = FunctionPass {
            composed: &composed,
            function: &function,
            encoding,
            render_size,
            fields: Vec::new(),
            label: self.label.unwrap_or_else(|| "Bake".to_owned()),
        };
        pass.add_to(graph)
    }
}

/// `function` composed into a shader of its own, which `entry` writes the entry point of, given
/// the written names, the image's size in pixels as a WGSL `vec2f` expression and the root
/// function's name; its uniform block holds that size, then `consumer_fields` (each a name and a
/// WGSL type), which [`FunctionPass::fields`] connects.
pub(super) fn compose_with_size(
    function: &FunctionShader,
    consumer_fields: &[(&str, &str)],
    entry: impl FnOnce(&WrittenNames, &str, &str) -> Result<String>,
) -> Result<ComposedShader> {
    let mut fields = vec![(WIDTH_FIELD, "f32"), (HEIGHT_FIELD, "f32")];
    fields.extend_from_slice(consumer_fields);
    function.compose(&fields, |written, root| {
        let inputs = written.prelude_item(UNIFORM_VARIABLE)?;
        let width = written.prelude_member(UNIFORM_STRUCT, WIDTH_FIELD)?;
        let height = written.prelude_member(UNIFORM_STRUCT, HEIGHT_FIELD)?;
        entry(
            written,
            &format!("vec2f({inputs}.{width}, {inputs}.{height})"),
            root,
        )
    })
}

/// A fullscreen pass writing, at each pixel of an image of the render size, what a shader composed
/// by [`compose_with_size`] gives, its leaves bound as [`FunctionShader::own_bindings`] says.
pub(super) struct FunctionPass<'a> {
    pub(super) composed: &'a ComposedShader,
    pub(super) function: &'a FunctionShader,
    /// What the image holds: the shader's output.
    pub(super) encoding: Encoding,
    pub(super) render_size: OutputPin<DtyImageSize>,
    /// Each consumer field the shader was composed with, by the name it was given, and its
    /// producer.
    pub(super) fields: Vec<(&'static str, OutputPin<TypedAtConstruction>)>,
    pub(super) label: String,
}

impl FunctionPass<'_> {
    pub(super) fn add_to(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let FunctionPass {
            composed,
            function,
            encoding,
            render_size,
            fields,
            label,
        } = self;
        let size = {
            let mut size = HirSplitImageSize::new();
            size.size.connect(render_size);
            graph.add_node(size)
        };
        let color_attachment = {
            let mut attachment = HirInitialColorAttachment::new(encoding)?;
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            graph.add_node(attachment)?
        };
        let bindings = function.own_bindings();
        // The pass's pins are named after the fields and bindings as the shader writes them.
        let field = |prelude_name: &str| composed.member(UNIFORM_STRUCT, prelude_name);
        let reads = (bindings.iter())
            .filter_map(|binding| match binding.kind {
                LeafBindingKind::Texture(accepts) => Some((binding.name.as_str(), accepts)),
                LeafBindingKind::Field(_) | LeafBindingKind::Sampler | LeafBindingKind::Rows => {
                    None
                }
            })
            .map(|(name, accepts)| Ok((composed.binding(name)?.to_owned(), accepts.clone())))
            .collect::<Result<Vec<_>>>()?;
        let mut pass = HirFullscreenPass::new(
            &composed.wgsl,
            texture_format_of(&encoding)?,
            TextureReads::ByName(reads),
        )?;
        pass.label = Some(label);
        pass.color_attachment.connect(color_attachment);
        pass.input_pin(field(WIDTH_FIELD)?)?.connect(size.width)?;
        pass.input_pin(field(HEIGHT_FIELD)?)?.connect(size.height)?;
        for (name, producer) in fields {
            pass.input_pin(field(name)?)?.connect(producer)?;
        }
        for LeafBinding { name, leaf, kind } in bindings {
            match kind {
                LeafBindingKind::Field(encoding) => {
                    let field = field(&name)?;
                    pass.declare_uniform_field(field, *encoding, None)?;
                    pass.input_pin(field)?.connect(leaf.producer.clone())?;
                }
                LeafBindingKind::Texture(_) | LeafBindingKind::Rows => {
                    pass.input_pin(composed.binding(&name)?)?
                        .connect(leaf.producer.clone())?;
                }
                LeafBindingKind::Sampler => {
                    pass.input_pin(composed.binding(&name)?)?
                        .connect(graph.add_node(linear_sampler()))?;
                }
            }
        }
        graph.add_node(pass)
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
    use slots::prelude::NumberValue;
    use slots::{AlphaEncoding, FloatWidth, Form, InputKind, SlotId, ValueType};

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
            Vec::new(),
            CodeEnvironment::none(),
        )
        .unwrap()
    }

    fn color_map() -> HirValueFunction {
        HirValueFunction::new("fn main(position: vec2f) -> vec4f { let t = clamp(gradient(position), 0.0, 1.0); return vec4f(t, 1.0 - t, 0.5, 1.0); }", "main", of_a_position(COLOR), vec![(
            SlotId::new("gradient").unwrap(),
            of_a_position(Encoding::Number(FloatWidth::F32)),
            InputKind::Ordinary,
        )], Vec::new(), CodeEnvironment::none())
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
                Vec::new(),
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
                Vec::new(),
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
            Vec::new(),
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
                Vec::new(),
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
                Vec::new(),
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
                Vec::new(),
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
            Vec::new(),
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
                Vec::new(),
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
                Vec::new(),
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
