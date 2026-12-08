use super::function_pass::{EntryNames, FunctionPass, PassStored};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyImageSize, DtyVector2};
use slots::{AlphaEncoding, Encoding, Form, GridShape, InheritedRole, LeafType, SlotType, Stored};
use utils::{Result, internal_error};

/// The uniform fields holding the arguments and the values shown, each a `(start, end)`.
pub(super) const ARGUMENTS_FIELD: &str = "viewed_arguments";
const VALUES_FIELD: &str = "viewed_values";

/// The input pin of the function a plot or a colour ramp draws.
pub const DRAWN_FUNCTION_INPUT: &str = "function";

/// What a plot or a colour ramp draws in, which the preview shows without converting it: linear
/// light, premultiplied. A caller free to choose reads a ramp's colours in it.
pub const PREVIEW_ENCODING: Encoding = Encoding::linear_color(AlphaEncoding::Premultiplied);

/// The graph of a function of one number computing one, drawn white into an image of the render
/// size: the arguments `viewed_arguments` gives from its left edge to its right, the values
/// `viewed_values` gives from its bottom to its top - inputs, so panning recompiles nothing. Per
/// column of pixels, the function at the column's two edges, the span between them filled,
/// antialiased: a jump (a constant key, a folded Bezier segment) is drawn whole, however steep.
/// Over grey axes, where they are in view, on a transparent background, in [`PREVIEW_ENCODING`].
/// See `307-ValueFunctions in the Compiler.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirPlot {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    /// The size of the image, playing the render size.
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    #[hir_node(inherited_role = InheritedRole::ViewedArguments)]
    pub viewed_arguments: InputPin<DtyVector2>,
    #[hir_node(inherited_role = InheritedRole::ViewedValues)]
    pub viewed_values: InputPin<DtyVector2>,
    function_type: ValueFunctionType,
}

impl HirPlot {
    /// Errors unless `function_type` is a function of one number computing one
    /// ([`is_shown_as_a_plot`]).
    pub fn new(function_type: ValueFunctionType) -> Result<Self> {
        if !is_shown_as_a_plot(&function_type) {
            return Err(internal_error!(
                "plotting a {}, which is no function of one number computing one",
                function_type.pin_type()
            ));
        }
        Ok(hir_plot_with_pins!({
            label: None,
            function: InputPin::new_typed(DRAWN_FUNCTION_INPUT, function_type.pin_type()),
            function_type,
        }))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", self.data_type())]
    }
}

/// Whether a ValueFunction of `function` is plotted: a function of one number - a `Number`, a
/// `Percentage`, a `Length`... - computing one of one component - interpolable, so no integer,
/// bool nor event - with no alpha.
pub(crate) fn is_shown_as_a_plot(function: &ValueFunctionType) -> bool {
    let leaf = function.leaf_type();
    let value_type = *leaf.value_type();
    is_of_one_number(leaf.form())
        && !leaf.wrappers().with_alpha
        && value_type.component_count() == Some(1)
        && value_type.is_interpolable()
}

/// Whether `form` is a function of one number, which a plot or a ramp shows along its width, as
/// a bake lays it on a row (`GridShape::Texture1D`).
pub(super) fn is_of_one_number(form: &Form) -> bool {
    GridShape::of_function(form) == Some(GridShape::Texture1D)
}

impl DataOutputNode for HirPlot {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(LeafType::holding(
            &PREVIEW_ENCODING,
            Form::FUNCTION_OF_A_POSITION_2D,
        )))
    }
}

impl TypedHirNode for HirPlot {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let pass = FunctionPass {
            function: &self.function,
            function_type: &self.function_type,
            stored: PassStored::Known(Stored::of_shader_encoding(PREVIEW_ENCODING)?),
            image_size: self.render_size.require_producer()?,
            vector_fields: vec![
                (ARGUMENTS_FIELD, self.viewed_arguments.require_producer()?),
                (VALUES_FIELD, self.viewed_values.require_producer()?),
            ],
            label: self.label.clone().unwrap_or_else(|| "Plot".to_owned()),
        };
        pass.add_to(graph, fragment_wgsl)
    }
}

/// The fragment stage of a plot, writing premultiplied light.
fn fragment_wgsl(names: &EntryNames) -> Result<String> {
    let arguments = names.field(ARGUMENTS_FIELD)?;
    let values = names.field(VALUES_FIELD)?;
    let footprint = names.footprint()?;
    let EntryNames { size, root, .. } = names;
    Ok(format!(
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
    {footprint} = vec2f(max(abs(per_column), 1e-6));
    let left = arguments.x + column * per_column;
    // TODO(Editor) the function is evaluated twice per pixel, though it depends only on the
    // column: once per column edge, in a pass one pixel high, if plots get costly.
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
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::test_utils::{compile_blocking, function_of_one, reads_role};
    use crate::wgsl_composer::CodeEnvironment;
    use slots::ValueType;

    /// A function of a number computing one, or a percentage of one; never one of a position, nor
    /// one computing a colour, which a ramp shows.
    #[test]
    fn only_a_function_of_one_number_computing_one_is_shown_as_a_plot() {
        let number = Encoding::Number;
        assert!(is_shown_as_a_plot(&function_of_one(
            ValueType::Number,
            number
        )));
        assert!(is_shown_as_a_plot(&function_of_one(
            ValueType::Percentage,
            Encoding::Percentage
        )));
        assert!(!is_shown_as_a_plot(&function_of_one(
            ValueType::Position2D,
            number
        )));
        assert!(!is_shown_as_a_plot(&function_of_one(
            ValueType::Number,
            PREVIEW_ENCODING
        )));
        assert!(!is_shown_as_a_plot(&ValueFunctionType {
            encoding: number.into(),
            form: Form::Value,
        }));
    }

    /// The view is the plot's input, given at each render: moving it recompiles nothing.
    #[test]
    fn a_plot_reads_its_view_as_inputs() {
        let function_type = function_of_one(ValueType::Number, Encoding::Number);
        let mut graph = HirGraph::new();
        let sine = graph.add_node(
            HirValueFunction::new(
                "fn main(t: f32) -> f32 { return sin(t); }",
                "main",
                function_type.clone(),
                vec![],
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
        assert!(reads_role(&executable, InheritedRole::ViewedArguments));
        assert!(reads_role(&executable, InheritedRole::ViewedValues));
    }
}
