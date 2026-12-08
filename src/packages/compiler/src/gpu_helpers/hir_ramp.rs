use super::function_pass::{EntryNames, FunctionPass};
use super::hir_plot::{ARGUMENTS_FIELD, is_of_one_number};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::uniform_field::wgsl_type_of;
use runtime::operations::prelude::{DataType, DtyImageSize, DtyVector2};
use slots::{Form, InheritedRole, LeafType, SlotType, Stored};
use utils::{Result, internal_error};

/// A function of one number computing a colour, shown as a ramp of the render size: each column
/// of pixels the colour at the argument its centre stands for, the arguments `viewed_arguments`
/// gives from its left edge to its right - an input, so panning recompiles nothing. In the
/// function's own encoding, its transparency kept, for whatever shows it to draw over a
/// checkerboard.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirRamp {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    /// The size of the image, playing the render size.
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    #[hir_node(inherited_role = InheritedRole::ViewedArguments)]
    pub viewed_arguments: InputPin<DtyVector2>,
    function_type: ValueFunctionType,
}

impl HirRamp {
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
        Ok(hir_ramp_with_pins!({
            label: None,
            function: InputPin::new_typed("function", pin_type),
            // A colour in a space known only at runtime is drawn converted out of it.
            function_type: ValueFunctionType {
                encoding: function_type.encoding.in_transit().into(),
                ..function_type
            },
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
    is_of_one_number(function) && function.encoding.value_type().is_color()
}

impl DataOutputNode for HirRamp {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(LeafType::holding(
            &self.function_type.encoding.in_transit(),
            Form::IMAGE,
        )))
    }
}

impl TypedHirNode for HirRamp {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let encoding = self.function_type.encoding.in_transit();
        let output = wgsl_type_of(&encoding)?;
        let pass = FunctionPass {
            function: &self.function,
            function_type: &self.function_type,
            stored: Stored::of_shader_encoding(encoding)?,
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
