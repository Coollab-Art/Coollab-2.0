use super::function_shader::{
    FOOTPRINT_VARIABLE, FunctionShader, ImageFilter, UNIFORM_STRUCT, UNIFORM_VARIABLE,
};
use super::hir_bake::{FunctionPass, compose_with_size};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::uniform_field::wgsl_type_of;
use runtime::operations::prelude::{DataType, DtyImageSize, DtyVector2};
use slots::{AlphaEncoding, Encoding, Form, InheritedRole, LeafType, Role, SlotType};
use utils::{Result, internal_error};

/// The uniform fields holding the arguments and the values shown, each a `(start, end)`.
pub(super) const ARGUMENTS_FIELD: &str = "plotted_arguments";
const VALUES_FIELD: &str = "plotted_values";

/// What a plot is drawn in: a white curve over grey axes, on a transparent background.
const PLOT_ENCODING: Encoding = Encoding::linear_float_color(AlphaEncoding::Premultiplied);

/// The graph of a function of one number computing one, drawn into an image of the render size:
/// the arguments `plotted_arguments` gives from its left edge to its right, the values
/// `plotted_values` gives from its bottom to its top - inputs, so panning recompiles nothing. Per
/// column of pixels, the function at the column's two edges, the span between them filled,
/// antialiased: a jump (a constant key, a folded Bezier segment) is drawn whole, however steep.
/// Over the axes, where they are in view. See `307-ValueFunctions in the Compiler.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirPlot {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    /// The size of the image, playing the render size.
    pub render_size: InputPin<DtyImageSize>,
    pub plotted_arguments: InputPin<DtyVector2>,
    pub plotted_values: InputPin<DtyVector2>,
    function_type: ValueFunctionType,
}

impl HirPlot {
    /// Errors unless `function_type` is a function of one number computing one ([`is_plotted`]).
    pub fn new(function_type: ValueFunctionType) -> Result<Self> {
        if !is_plotted(&function_type) {
            return Err(internal_error!(
                "plotting a {}, which is no function of one number computing one",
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
            plotted_values: InputPin::new(VALUES_FIELD)
                .with_role(Role::Inherited(InheritedRole::PlottedValues)),
            function_type,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", self.data_type())]
    }
}

/// Whether a ValueFunction of `function` is plotted: a function of one number - a `Number`, a
/// `Percentage`, a `Length`... - computing one.
pub(crate) fn is_plotted(function: &ValueFunctionType) -> bool {
    is_of_one_number(function) && wgsl_type_of(&function.encoding).is_ok_and(|ty| ty == "f32")
}

/// Whether `function` is a function of one number, which a plot or a ramp shows along its width.
pub(super) fn is_of_one_number(function: &ValueFunctionType) -> bool {
    match &function.form {
        Form::Function { parameters } => matches!(
            parameters.as_slice(),
            [only] if parameter_wgsl_type(only.value_type).is_ok_and(|ty| ty == "f32")
        ),
        Form::Value | Form::List => false,
    }
}

impl DataOutputNode for HirPlot {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(LeafType::holding(
            &PLOT_ENCODING,
            Form::IMAGE,
        )))
    }
}

impl TypedHirNode for HirPlot {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let render_size = self.render_size.require_producer()?;
        let function = FunctionShader::of(
            graph,
            &self.function,
            &self.function_type,
            ImageFilter::default(),
        )?;
        let composed = compose_with_size(
            &function,
            &[(ARGUMENTS_FIELD, "vec2f"), (VALUES_FIELD, "vec2f")],
            |written, size, root| {
                let inputs = written.prelude_item(UNIFORM_VARIABLE)?;
                let field = |name| -> Result<String> {
                    Ok(format!(
                        "{inputs}.{}",
                        written.prelude_member(UNIFORM_STRUCT, name)?
                    ))
                };
                Ok(fragment_wgsl(&PlotNames {
                    size,
                    arguments: &field(ARGUMENTS_FIELD)?,
                    values: &field(VALUES_FIELD)?,
                    footprint: written.prelude_item(FOOTPRINT_VARIABLE)?,
                    root,
                }))
            },
        )?;
        let pass = FunctionPass {
            composed: &composed,
            function: &function,
            encoding: PLOT_ENCODING,
            render_size,
            fields: vec![
                (
                    ARGUMENTS_FIELD,
                    self.plotted_arguments.require_producer()?.into_output_pin(),
                ),
                (
                    VALUES_FIELD,
                    self.plotted_values.require_producer()?.into_output_pin(),
                ),
            ],
            label: self.label.unwrap_or_else(|| "Plot".to_owned()),
        };
        pass.add_to(graph)
    }
}

/// What the entry point of a plot reads, as its shader writes them.
struct PlotNames<'a> {
    /// The image's size in pixels, a `vec2f`.
    size: &'a str,
    arguments: &'a str,
    values: &'a str,
    footprint: &'a str,
    root: &'a str,
}

/// The fragment stage of a plot, writing premultiplied light.
fn fragment_wgsl(names: &PlotNames) -> String {
    let PlotNames {
        size,
        arguments,
        values,
        footprint,
        root,
    } = names;
    format!(
        r"
// The curve's thickness, in pixels.
const CURVE_WIDTH: f32 = 1.5;

// How much of the pixel starting at `start` a line one pixel wide centred on `at` covers.
fn axis_coverage(start: f32, at: f32) -> f32 {{
    return clamp(min(start + 1.0, at + 0.5) - max(start, at - 0.5), 0.0, 1.0);
}}

@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {{
    let size = {size};
    let arguments = {arguments};
    let values = {values};
    let per_column = (arguments.y - arguments.x) / size.x;
    // The rows of pixels, counted from the top, per unit of value.
    let rows_per_value = size.y / (values.y - values.x);
    let column = floor(pixel.x);
    let row = floor(pixel.y);
    {footprint} = max(abs(per_column), 1e-6);
    let left = arguments.x + column * per_column;
    let row_at_left = (values.y - {root}(left)) * rows_per_value;
    let row_at_right = (values.y - {root}(left + per_column)) * rows_per_value;
    let top = min(row_at_left, row_at_right) - 0.5 * CURVE_WIDTH;
    let bottom = max(row_at_left, row_at_right) + 0.5 * CURVE_WIDTH;
    var curve = clamp(min(row + 1.0, bottom) - max(row, top), 0.0, 1.0);
    // A value no number holds (a division by 0) draws nothing.
    if !(abs(top) < 1e30 && abs(bottom) < 1e30) {{
        curve = 0.0;
    }}
    let axes = max(
        axis_coverage(row, values.y * rows_per_value),
        axis_coverage(column, -arguments.x / per_column),
    );
    let axis_color = vec4f(0.5, 0.5, 0.5, 1.0) * 0.5 * axes;
    return vec4f(curve) + axis_color * (1.0 - curve);
}}
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::test_utils::compile_blocking;
    use crate::wgsl_composer::CodeEnvironment;
    use runtime::operations::prelude::Executable;
    use slots::{FloatWidth, Parameter, Parameters, ValueType};
    use std::borrow::Cow;

    fn of_a(parameter: ValueType, encoding: Encoding) -> ValueFunctionType {
        ValueFunctionType {
            encoding,
            form: Form::Function {
                parameters: Parameters::new(vec![Parameter {
                    id: Cow::Borrowed("t"),
                    value_type: parameter,
                }])
                .unwrap(),
            },
        }
    }

    fn plays(executable: &Executable, role: InheritedRole) -> bool {
        (executable.entry_function().code.parameters.values())
            .any(|parameter| parameter.role == Some(Role::Inherited(role.clone())))
    }

    /// A function of a number computing one, or a percentage of one; never one of a position, nor
    /// one computing a colour, which a ramp shows.
    #[test]
    fn only_a_function_of_one_number_computing_one_is_plotted() {
        let number = Encoding::Number(FloatWidth::F32);
        assert!(is_plotted(&of_a(ValueType::Number, number)));
        assert!(is_plotted(&of_a(
            ValueType::Percentage,
            Encoding::Percentage(slots::ChannelWidth::F32)
        )));
        assert!(!is_plotted(&of_a(ValueType::Position2D, number)));
        assert!(!is_plotted(&of_a(ValueType::Number, PLOT_ENCODING)));
        assert!(!is_plotted(&ValueFunctionType {
            encoding: number,
            form: Form::Value,
        }));
    }

    /// The view is the plot's input, given at each render: moving it recompiles nothing.
    #[test]
    fn a_plot_reads_its_view_as_inputs() {
        let function_type = of_a(ValueType::Number, Encoding::Number(FloatWidth::F32));
        let mut graph = HirGraph::new();
        let sine = graph.add_node(
            HirValueFunction::new(
                "fn main(t: f32) -> f32 { return sin(t); }",
                "main",
                function_type.clone(),
                vec![],
                Vec::new(),
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        let plot = {
            let mut plot = HirPlot::new(function_type).unwrap();
            plot.function.connect(sine).unwrap();
            graph.add_node(plot)
        };
        graph.set_output(plot);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        assert!(plays(&executable, InheritedRole::PlottedArguments));
        assert!(plays(&executable, InheritedRole::PlottedValues));
    }
}
