use super::function_pass::{EntryNames, FunctionPass, PassStored};
use super::hir_plot::{ARGUMENTS_FIELD, DRAWN_FUNCTION_INPUT, is_of_one_number};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::uniform_field::wgsl_type_of;
use runtime::operations::prelude::{DataType, DtyImageSize, DtyVector2};
use slots::{AlphaEncoding, CodeEncoding, Encoding};
use slots::{Form, InheritedRole, LeafType, SlotType, Stored};
use utils::{Result, internal_error};

/// A function of one number computing a colour, shown as a ramp of the render size: each column
/// of pixels the colour at the argument its centre stands for, the arguments `viewed_arguments`
/// gives from its left edge to its right - an input, so panning recompiles nothing. In the
/// function's own encoding, its transparency kept, for whatever shows it to draw over a
/// checkerboard.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirColorRamp {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    /// The size of the image, playing the render size.
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    #[hir_node(inherited_role = InheritedRole::ViewedArguments)]
    pub viewed_arguments: InputPin<DtyVector2>,
    /// The function, read in `encoding`.
    function_type: ValueFunctionType,
    /// What it draws in.
    encoding: Encoding,
}

impl HirColorRamp {
    /// What a caller free to choose reads its function's colours in, which it then draws with no
    /// conversion: linear light, premultiplied, as the preview shows it.
    pub const ENCODING: Encoding = Encoding::linear_color(AlphaEncoding::Premultiplied);

    /// Errors unless `function_type` is a function of one number computing a colour
    /// ([`is_shown_as_a_ramp`]).
    pub fn new(function_type: ValueFunctionType) -> Result<Self> {
        if !is_shown_as_a_ramp(&function_type) {
            return Err(internal_error!(
                "showing a {} as a ramp, which is no function of one number computing a colour",
                function_type.pin_type()
            ));
        }
        let pin_type = function_type.pin_type();
        // A colour in a space known only at runtime is drawn converted into linear sRGB, which
        // the preview shows without converting it.
        let encoding = match function_type.encoding {
            CodeEncoding::Fixed(encoding) => encoding,
            CodeEncoding::ColorSpaceAtRuntime { alpha } => Encoding::linear_color(alpha),
        };
        Ok(hir_color_ramp_with_pins!({
            label: None,
            function: InputPin::new_typed(DRAWN_FUNCTION_INPUT, pin_type),
            function_type: ValueFunctionType {
                encoding: encoding.into(),
                ..function_type
            },
            encoding,
        }))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", self.data_type())]
    }
}

/// Whether a ValueFunction of `function` is shown as a ramp: a function of one number computing a
/// colour.
pub(crate) fn is_shown_as_a_ramp(function: &ValueFunctionType) -> bool {
    is_a_ramp(&function.encoding.leaf_type(function.form.clone()))
}

/// Whether a function of `leaf` is shown as a ramp ([`is_shown_as_a_ramp`]).
pub(crate) fn is_a_ramp(leaf: &LeafType) -> bool {
    is_of_one_number(leaf.form()) && leaf.value_type().is_color()
}

impl DataOutputNode for HirColorRamp {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(LeafType::holding(
            &self.encoding,
            Form::IMAGE,
        )))
    }
}

impl TypedHirNode for HirColorRamp {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let encoding = self.encoding;
        let output = wgsl_type_of(&encoding)?;
        let pass = FunctionPass {
            function: &self.function,
            function_type: &self.function_type,
            stored: PassStored::Known(Stored::of_shader_encoding(encoding)?),
            image_size: self.render_size.require_producer()?,
            vector_fields: vec![(ARGUMENTS_FIELD, self.viewed_arguments.require_producer()?)],
            label: self.label.clone().unwrap_or_else(|| "Ramp".to_owned()),
        };
        pass.add_to(graph, |names| {
            let arguments = names.field(ARGUMENTS_FIELD)?;
            let footprint = names.footprint()?;
            let EntryNames { size, root, .. } = names;
            Ok(format!(
                r"
@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) {output} {{
    let arguments = {arguments};
    let per_column = (arguments.y - arguments.x) / {size}.x;
    {footprint} = vec2f(max(abs(per_column), 1e-6));
    return {root}(arguments.x + pixel.x * per_column);
}}
"
            ))
        })
    }
}
