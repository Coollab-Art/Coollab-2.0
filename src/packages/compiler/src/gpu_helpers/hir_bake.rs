use super::function_pass::{FunctionPass, PassStored};
use super::function_shader::{fragment_footprint_wgsl, set_footprint_wgsl};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::uniform_field::wgsl_type_of_code;
use runtime::operations::prelude::{DataType, DtyImageSize, DtyOutside, DtyRegion2D, Outside};
use slots::prelude::IntegerValue;
use slots::{
    Backdrop, CodeEncoding, Form, Format, GridShape, InheritedRole, SlotType, StorageFormats,
    Stored,
};
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// A ValueFunction made data: evaluated at the centre of each texel of a grid, in the encoding
/// of its type, which what it computes is converted to - a colour in a space known only at
/// runtime kept in it, its image's `Stored` given then - stored in a format its reader allows
/// (`Stored::baked`). A function of a `Position2D` fills an image of `resolution` spanning the
/// scene frame (`slots`'s `frame.rs`), or `region` where its readers read more of it
/// (`insert_bakes`), or another image's (`bake_at_the_texels_of`), which its image says it spans
/// (`HirSetImageSpan`), clamped outside it unless `outside` says otherwise; one of one float a
/// row of texels as wide as `resolution`, spanning [0, 1]. A single value or a constant function wired in fills the
/// image. Its data keeps the function's form - an image, or a row for a function of one float - so
/// a consumer composing a function reads it back as one along its grid (`FunctionShader`'s
/// `Called::Sample`). See
/// `307-ValueFunctions in the Compiler.md` and `327-The Bake as One Mechanism.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirBake {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    /// The size of the grid: a 2D one's, a 1D one's width. Plays the render size.
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub resolution: InputPin<DtyImageSize>,
    /// The region a 2D grid covers: the frame of `resolution` without one.
    pub(crate) region: Option<InputPin<DtyRegion2D>>,
    /// What its image is outside its region: its edge without one, the closest guess of the
    /// function.
    pub(crate) outside: Option<InputPin<DtyOutside>>,
    /// The opaque colour its image shows past its region where `outside` is transparent
    /// (`HirSetImageSpan::backdrop`).
    pub(crate) backdrop: Option<Backdrop>,
    function_type: ValueFunctionType,
    stored: PassStored,
    grid: GridShape,
}

impl HirBake {
    /// [`Self::new_stored_in`] the format of its own type.
    pub fn new(function_type: ValueFunctionType) -> Result<Self> {
        Self::new_stored_in(function_type, None)
    }

    /// Errors unless `function_type` is a function of one parameter with a grid
    /// (`GridShape::of_parameter`), or a constant one, which fills an image; stored in one of
    /// `formats` when given (`Stored::baked`).
    pub fn new_stored_in(
        function_type: ValueFunctionType,
        formats: Option<&StorageFormats>,
    ) -> Result<Self> {
        let function_type = match function_type.form {
            Form::Value => ValueFunctionType {
                form: Form::FUNCTION_OF_A_POSITION_2D,
                ..function_type
            },
            Form::Function { .. } | Form::List => function_type,
        };
        // The why of a grid missing is `of_parameter`'s.
        let parameters = match &function_type.form {
            Form::Function { parameters } => parameters.as_slice(),
            Form::Value | Form::List => &[],
        };
        let [only] = parameters else {
            return Err(unsupported_error!(
                "baking a {}: only a function of one parameter has a grid",
                PinType::ValueFunction(function_type)
            ));
        };
        let grid = GridShape::of_parameter(only.value_type)?;
        let stored = match function_type.encoding {
            CodeEncoding::Fixed(encoding) => PassStored::Known(Stored::baked(encoding, formats)?),
            // Kept in its space, so a reader in that space converts nothing: in the format of
            // every space it may be in.
            CodeEncoding::ColorSpaceAtRuntime { .. } => {
                let mut possible = (function_type.encoding.possible_encodings().into_iter())
                    .map(|encoding| Stored::baked(encoding, formats).map(|stored| stored.format()));
                let format = possible
                    .next()
                    .internal_context("a colour in a space known at runtime may be in none")??;
                for other in possible {
                    if other? != format {
                        return Err(unsupported_error!(
                            "baking a colour in a space chosen at runtime where its spaces are stored in different formats"
                        ));
                    }
                }
                PassStored::InComputedSpace(format)
            }
        };
        Ok(hir_bake_with_pins!({
            label: None,
            function: InputPin::new_typed("function", function_type.pin_type()),
            backdrop: None,
            function_type,
            stored,
            grid,
        }))
    }

    /// The bake of a ValueFunction of `function` into the data a pin of `reader` reads
    /// ([`baked_function_type`]: a shape drawn, as a colour or its coverage), stored in one of `formats` when
    /// given.
    pub fn read_by(
        function: &ValueFunctionType,
        reader: &DataType,
        formats: Option<&StorageFormats>,
    ) -> Result<Self> {
        Self::new_stored_in(baked_function_type(function, reader)?, formats)
    }

    /// The function it bakes, as its image gives it.
    pub fn function_type(&self) -> &ValueFunctionType {
        &self.function_type
    }

    /// The format its image is stored in.
    pub fn format(&self) -> Format {
        self.stored.format()
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", PinType::Data(self.data_type()))]
    }
}

impl DataOutputNode for HirBake {
    /// Of its encoding, keeping its function's form: an image, or a row of texels.
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(
            (self.function_type.encoding).leaf_type(self.function_type.form.clone()),
        ))
    }
}

impl TypedHirNode for HirBake {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let encoding = self.function_type.encoding;
        let grid = self.grid;
        let size = match grid {
            GridShape::Texture2D => self.resolution.require_producer()?,
            GridShape::Texture1D => {
                let split = {
                    let mut split = HirSplitImageSize::new();
                    split.size.connect(self.resolution.require_producer()?);
                    graph.add_node(split)
                };
                let mut row = HirImageSizeFromComponents::new();
                row.width.connect(split.width);
                row.height
                    .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
                graph.add_node(row)
            }
        };
        let region = (self.region.as_ref())
            .map(|region| region.require_producer())
            .transpose()?;
        let corners = region.map(|region| {
            let mut corners = HirRegionCorners::new();
            corners.region.connect(region);
            graph.add_node(corners)
        });
        let label = (self.label.clone()).unwrap_or_else(|| "Bake".to_owned());
        let pass = FunctionPass {
            function: &self.function,
            function_type: &self.function_type,
            stored: self.stored,
            image_size: size,
            vector_fields: (corners.iter())
                .flat_map(|corners| [(REGION_MIN, corners.min), (REGION_MAX, corners.max)])
                .collect(),
            label: label.clone(),
        };
        let baked = pass.add_to(graph, |names| {
            let output = wgsl_type_of_code(&encoding)?;
            let (point, set_footprint) = match (grid, region) {
                (GridShape::Texture2D, None) => (
                    format!(
                        "{}(pixel.xy, size)",
                        names.written.prelude_item("scene_from_pixel")?
                    ),
                    fragment_footprint_wgsl(names.written, "point")?,
                ),
                (GridShape::Texture2D, Some(_)) => (
                    format!(
                        "{}(pixel.xy / size, {}, {})",
                        names.written.prelude_item("scene_from_uv_in_region")?,
                        names.field(REGION_MIN)?,
                        names.field(REGION_MAX)?
                    ),
                    fragment_footprint_wgsl(names.written, "point")?,
                ),
                (GridShape::Texture1D, Some(_)) => {
                    return Err(internal_error!("a row of texels baked over a 2D region"));
                }
                (GridShape::Texture1D, None) => (
                    "pixel.x / size.x".to_owned(),
                    set_footprint_wgsl(names.written, "vec2f(1.0 / size.x)")?,
                ),
            };
            Ok(format!(
                r"
@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) {output} {{
    let size = {};
    let point = {point};
    {set_footprint}
    return {}(point);
}}
",
                names.size, names.root
            ))
        })?;
        let outside = match &self.outside {
            Some(outside) => outside.require_producer()?,
            None => graph.add_node(HirConstant::new(Outside::Clamp)),
        };
        let mut spanned = HirSetImageSpan::new(self.data_type());
        spanned.label = Some(label);
        spanned.image.connect(baked)?;
        spanned.outside.connect(outside);
        spanned.backdrop = self.backdrop;
        if let Some(region) = region {
            spanned.set_region(region);
        }
        Ok(graph.add_node(spanned))
    }
}

/// The uniform fields a bake over a region reads its corners from.
const REGION_MIN: &str = "region_min";
const REGION_MAX: &str = "region_max";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_helpers::encoding_read_as;
    use crate::hir_graph::HirGraph;
    use crate::pin::image_data_leaf_type;
    use crate::rendered_output_type;
    use crate::test_utils::{
        compile_blocking, compile_root_blocking, function_of_one, image_function,
        image_function_type,
    };
    use crate::wgsl_composer::CodeEnvironment;
    use runtime::operations::prelude::Operation;
    use slots::prelude::{ColorValue, EnumValue, NumberValue};
    use slots::{AlphaEncoding, Encoding, Form, InputKind, SampleType, SlotId, ValueType};

    const COLOR: Encoding = Encoding::linear_color(AlphaEncoding::Premultiplied);

    fn number() -> ValueFunctionType {
        ValueFunctionType {
            encoding: Encoding::Number.into(),
            form: Form::Value,
        }
    }

    /// 0 at the centre, 1 at `radius`.
    fn radial_gradient() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(position: vec2f) -> f32 { return length(position) / radius(); }",
            "main",
            image_function_type(Encoding::Number),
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
            image_function_type(COLOR),
            vec![(
                SlotId::new("gradient").unwrap(),
                image_function_type(Encoding::Number),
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

    /// Baked at its root (`brought_to_render_size`).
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
            let mut bake = HirBake::new(image_function_type(Encoding::Number)).unwrap();
            bake.function.connect(half).unwrap();
            graph.add_node(bake)
        };
        assert_eq!(
            baked.pin_type().as_data_slot(),
            Some(&SlotType::function_of_a_position_2d(ValueType::Number))
        );
        graph.set_output(baked);
        let compiled = compile_blocking(Box::new(graph));
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }

    /// A colour with straight alpha read by a function of premultiplied ones.
    #[test]
    fn a_function_computing_another_encoding_than_its_caller_reads_is_converted() {
        let mut graph = HirGraph::new();
        let straight = graph.add_node(image_function(
            "fn main(position: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 0.5); }",
            Encoding::linear_color(AlphaEncoding::Straight),
        ));
        let darkened = {
            let mut darken = HirValueFunction::new(
                "fn main(position: vec2f) -> vec4f { return color(position) * 0.5; }",
                "main",
                image_function_type(COLOR),
                vec![(
                    SlotId::new("color").unwrap(),
                    image_function_type(COLOR),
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
        image_function(
            "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
            Encoding::SignedDistance,
        )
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
                image_function_type(COLOR),
                vec![(
                    SlotId::new("color").unwrap(),
                    image_function_type(COLOR),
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
        image_function(
            "fn main(position: vec2f) -> f32 { return clamp(2.0 - 2.0 * length(position), 0.0, 1.0); }",
            Encoding::Opacity,
        )
    }

    /// An opacity read as a colour is white at that alpha, computed premultiplied, then converted
    /// into the encoding its reader declares, straight or premultiplied alike.
    #[test]
    fn an_opacity_read_as_a_colour_is_white_at_its_alpha() {
        assert_eq!(
            encoding_read_as(&Encoding::Opacity.into(), ValueType::Color).unwrap(),
            slots::CodeEncoding::Fixed(COLOR),
            "`vec4f(alpha)`, not an opaque grey"
        );
        for alpha in [AlphaEncoding::Premultiplied, AlphaEncoding::Straight] {
            let read = Encoding::linear_color(alpha);
            let mut graph = HirGraph::new();
            let opacity = graph.add_node(opacity());
            let darkened = {
                let mut darken = HirValueFunction::new(
                    "fn main(position: vec2f) -> vec4f { return color(position) * 0.5; }",
                    "main",
                    image_function_type(read),
                    vec![(
                        SlotId::new("color").unwrap(),
                        image_function_type(read),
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
                    encoding: COLOR.into(),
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

    /// No image shows a number, so the root shows one computed by a function as the grey a colour
    /// input reads it as, rather than baking an image of numbers no display reads.
    #[test]
    fn a_number_function_at_the_root_is_shown_as_a_grey() {
        let mut graph = HirGraph::new();
        let half = graph.add_node(
            HirValueFunction::new(
                "fn main() -> f32 { return 0.5; }",
                "main",
                ValueFunctionType {
                    encoding: Encoding::Number.into(),
                    form: Form::Value,
                },
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        graph.set_output(half);
        let rendered = rendered_output_type(&graph.output_pin_specs()[0]).unwrap();
        let shown = image_data_leaf_type(&rendered).map(|image| *image.value_type());
        assert_eq!(shown, Some(ValueType::Color), "{rendered}");
    }

    /// A function of `wgsl`, computing a number of a position, read by nothing.
    fn number_of_a_position(wgsl: &str) -> HirValueFunction {
        image_function(wgsl, Encoding::Number)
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
                    encoding: COLOR.into(),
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

    /// No single value is baked from it, only an image (`insert_bakes`).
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
            let mut bake = HirBake::new(image_function_type(COLOR)).unwrap();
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
                    encoding: COLOR.into(),
                    form: Form::Value,
                },
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        let baked = {
            let mut bake = HirBake::new(image_function_type(COLOR)).unwrap();
            bake.function.connect(red).unwrap();
            graph.add_node(bake)
        };
        graph.set_output(baked);
        compiles(graph);
    }

    /// A colour of a number, a ramp from black to white.
    fn ramp() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(t: f32) -> vec4f { return vec4f(t, t, t, 1.0); }",
            "main",
            function_of_one(ValueType::Number, COLOR),
            vec![],
            CodeEnvironment::none(),
        )
        .unwrap()
    }

    /// Into a row of texels.
    #[test]
    fn a_function_of_a_number_is_baked_into_a_row() {
        let bake = HirBake::new(function_of_one(ValueType::Number, COLOR)).unwrap();
        assert_eq!(bake.grid, GridShape::Texture1D);
        let mut graph = HirGraph::new();
        let ramp = graph.add_node(ramp());
        let baked = {
            let mut bake = bake;
            bake.function.connect(ramp).unwrap();
            graph.add_node(bake)
        };
        graph.set_output(baked);
        let compiled = compile_blocking(Box::new(graph));
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }

    /// Of its own type's format where its reader allows it, else of one it allows; refused where
    /// none it allows holds what it computes.
    #[test]
    fn a_bake_is_stored_in_a_format_its_reader_allows() {
        let floats = StorageFormats::Sampled(SampleType::Float { filterable: true });
        let numbers =
            HirBake::new_stored_in(image_function_type(Encoding::Number), Some(&floats)).unwrap();
        assert!(floats.allows(&numbers.stored.format()));
        let colours = HirBake::new_stored_in(image_function_type(COLOR), Some(&floats)).unwrap();
        assert!(floats.allows(&colours.stored.format()));
        let unsigned = StorageFormats::Sampled(SampleType::Uint);
        assert!(HirBake::new_stored_in(image_function_type(COLOR), Some(&unsigned)).is_err());
    }

    /// A dark red computed in the space the Enum input `space` names, known only at runtime.
    fn red_in_a_runtime_space() -> HirValueFunction {
        let space = SlotId::new("space").unwrap();
        let mut red = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return vec4f(0.5, 0.1, 0.1, 1.0); }",
            "main",
            ValueFunctionType {
                encoding: CodeEncoding::ColorSpaceAtRuntime {
                    alpha: AlphaEncoding::Premultiplied,
                },
                form: image_function_type(COLOR).form,
            },
            vec![(
                space.clone(),
                ValueFunctionType {
                    encoding: Encoding::of_shader_value(ValueType::Enum).unwrap().into(),
                    form: Form::Value,
                },
                InputKind::Ordinary,
            )],
            CodeEnvironment::none(),
        )
        .unwrap();
        red.compute_in_space_of(&space).unwrap();
        red
    }

    /// Stored in the space it computes in, which its image's `Stored` follows at runtime, so
    /// nothing converts it on the way: shown at the root, it is converted from that `Stored`.
    #[test]
    fn a_colour_in_a_space_chosen_at_runtime_is_baked_in_it() {
        let graph = || {
            let mut graph = HirGraph::new();
            let oklab = graph.add_node(HirConstant::new(EnumValue::from_int(2, &[])));
            let red = {
                let mut red = red_in_a_runtime_space();
                red.input_pin("space").unwrap().connect(oklab).unwrap();
                graph.add_node(red)
            };
            let baked = {
                let mut bake =
                    HirBake::new(red_in_a_runtime_space().computed_type().clone()).unwrap();
                bake.function.connect(red).unwrap();
                graph.add_node(bake)
            };
            graph.set_output(baked);
            graph
        };
        let executable = compile_blocking(Box::new(graph())).unwrap();
        let operations = &executable.entry_function().code.operations;
        assert!(
            (operations.iter()).any(|operation| matches!(operation, Operation::StoredInSpace(_)))
        );
        assert!(
            !(operations.iter()).any(|operation| matches!(operation, Operation::ConvertImage(_))),
            "kept in the space it computes in"
        );
        compiles(graph());
    }

    #[test]
    fn a_function_of_a_colour_is_not_baked() {
        assert!(HirBake::new(function_of_one(ValueType::Color, COLOR)).is_err());
    }
}
