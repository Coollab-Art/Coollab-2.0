use super::function_shader::{
    FOOTPRINT_VARIABLE, FunctionShader, ImageFilter, UNIFORM_STRUCT, UNIFORM_VARIABLE,
};
use super::hir_bake::{FunctionPass, compose_with_size};
use super::hir_plot::{ARGUMENTS_FIELD, is_of_one_number};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::uniform_field::wgsl_type_of;
use runtime::operations::prelude::{DataType, DtyImageSize, DtyVector2};
use slots::{Form, InheritedRole, LeafType, Role, SlotType};
use utils::{Result, internal_error};

/// A function of one number computing a colour, shown as a ramp of the render size: each column
/// of pixels the colour at the argument its centre stands for, the arguments `plotted_arguments`
/// gives from its left edge to its right - an input, so panning recompiles nothing. In the
/// function's own encoding, its transparency kept, for whatever shows it to draw over a
/// checkerboard.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirRamp {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    /// The size of the image, playing the render size.
    pub render_size: InputPin<DtyImageSize>,
    pub plotted_arguments: InputPin<DtyVector2>,
    function_type: ValueFunctionType,
}

impl HirRamp {
    /// Errors unless `function_type` is a function of one number computing a colour
    /// ([`is_a_ramp`]).
    pub fn new(function_type: ValueFunctionType) -> Result<Self> {
        if !is_a_ramp(&function_type) {
            return Err(internal_error!(
                "showing a {} as a ramp, which is no function of one number computing a colour",
                function_type.pin_type()
            ));
        }
        Ok(Self {
            label: None,
            function: InputPin::new_typed("function", function_type.pin_type()),
            render_size: InputPin::new("render_size")
                .with_role(Role::Inherited(InheritedRole::render_size())),
            plotted_arguments: InputPin::new(ARGUMENTS_FIELD)
                .with_role(Role::Inherited(InheritedRole::PlottedArguments)),
            function_type,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", self.data_type())]
    }
}

/// Whether a ValueFunction of `function` is shown as a ramp: a function of one number computing a
/// colour.
pub(crate) fn is_a_ramp(function: &ValueFunctionType) -> bool {
    is_of_one_number(function) && function.encoding.value_type().is_color()
}

impl DataOutputNode for HirRamp {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(LeafType::holding(
            &self.function_type.encoding,
            Form::IMAGE,
        )))
    }
}

impl TypedHirNode for HirRamp {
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
        let output = wgsl_type_of(&encoding)?;
        let composed = compose_with_size(
            &function,
            &[(ARGUMENTS_FIELD, "vec2f")],
            |written, size, root| {
                let arguments = format!(
                    "{}.{}",
                    written.prelude_item(UNIFORM_VARIABLE)?,
                    written.prelude_member(UNIFORM_STRUCT, ARGUMENTS_FIELD)?
                );
                let footprint = written.prelude_item(FOOTPRINT_VARIABLE)?;
                Ok(format!(
                    r"
@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) {output} {{
    let arguments = {arguments};
    let per_column = (arguments.y - arguments.x) / {size}.x;
    {footprint} = max(abs(per_column), 1e-6);
    return {root}(arguments.x + pixel.x * per_column);
}}
"
                ))
            },
        )?;
        let pass = FunctionPass {
            composed: &composed,
            function: &function,
            encoding,
            render_size,
            fields: vec![(
                ARGUMENTS_FIELD,
                self.plotted_arguments.require_producer()?.into_output_pin(),
            )],
            label: self.label.unwrap_or_else(|| "Ramp".to_owned()),
        };
        pass.add_to(graph)
    }
}
