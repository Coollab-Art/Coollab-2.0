//! The functions wired into a rule's inputs: a function input's, which its code calls
//! (`image(q)`), and one lifted into a value input, which its code reads at the particle's
//! position. Each is composed into the kernels calling a stage that reads it, its single values
//! and its images arguments of the system's call, which the kernels bind - or, when it needs the
//! fragment stage no kernel has, baked first and read from its image.

use super::kernels::rule_input_name;
use crate::gpu_helpers::{
    FunctionLeaf, FunctionShader, HirBake, ImageFilter, LeafKind, LeafNames,
    REFERENCE_FRAME_HEIGHT_IN_PIXELS, needs_the_fragment_stage_error,
};
use crate::ir::*;
use crate::pin::{InputPin, OutputPin, TypedAtConstruction};
use runtime::UiNodePath;
use runtime::operations::prelude::*;
use slots::prelude::IntegerValue;
use slots::{
    Accepts, InputSlot, InputSlotContract, ResolvedConversion, Rounding, SlotId, SlotType,
    WireReading,
};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// How a rule reads one of its run-time inputs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RuleInputRead {
    /// A value input: a field of the kernels' `parameters` uniform.
    Value,
    /// A value input a function of a position is wired into: the function, called at the
    /// particle's position, which the stages reading it therefore read.
    Lifted,
    /// A function input, which the rule's code calls.
    Function,
}

/// How a rule reads the function wired into one of its inputs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FunctionRead {
    /// A function input's, which its code calls.
    Called,
    /// A value input's, called at the particle's position, which the stages reading it therefore
    /// read.
    Lifted,
}

/// The function wired into the run-time input `slot` of the rule placed by `rule`.
#[derive(Clone, Debug)]
pub struct RuleFunction {
    pub(crate) rule: UiNodePath,
    pub(crate) slot: SlotId,
    pub(crate) shader: FunctionShader,
    /// The type the rule reads it as: its function input's, or the value input's over the
    /// function's parameters.
    pub(crate) read: ValueFunctionType,
    pub(crate) read_as: FunctionRead,
}

/// How the kernels and the system's call name the leaves of the function wired into the input
/// `slot` of the rule of index `rule_index` among the system's rules sorted by id: apart from
/// every other input's, its single values fields of the `parameters` uniform.
pub(super) fn rule_leaf_names(rule_index: usize, slot: &SlotId) -> LeafNames {
    LeafNames {
        uniform_variable: "parameters",
        prefix: format!("{}_", rule_input_name(rule_index, slot)),
    }
}

/// The call's input slot of `leaf`, `id`, taking what its producer gives: a value as a value holds
/// it, which the kernel's uniform write narrows to its field; an image converted on its way into
/// what the function reads it as.
pub(super) fn leaf_slot(id: SlotId, leaf: &FunctionLeaf) -> Result<InputSlot> {
    let SlotType::Leaf(produced) = (leaf.producer.pin_type().slot_type())
        .with_internal_context(|| format!("the leaf `{}` is no data", leaf.name))?
    else {
        return Err(internal_error!("the leaf `{}` is a Bundle", leaf.name));
    };
    let accepts = match &leaf.kind {
        LeafKind::Value(_) => Accepts::of_cpu_value(*produced.value_type()),
        LeafKind::Image { accepts, .. } => accepts.clone(),
    };
    Ok(InputSlot::new(InputSlotContract::new(
        id, produced, accepts,
    )))
}

/// What is wired into `pin`, called as `read`: composed as it is when it runs in any stage, else
/// baked - a function of a 2D position - and read from its image, `filter` filtering both. The
/// bake covers the frame `render_size` frames, at [`REFERENCE_FRAME_HEIGHT_IN_PIXELS`] high, so
/// a simulation reading it behaves the same at every output resolution. A user error naming why
/// it needs the fragment stage where nothing bakes it; `input` names the input in it.
pub(super) fn resolve_function(
    graph: &mut IrGraph,
    pin: &InputPin<TypedAtConstruction>,
    read: &ValueFunctionType,
    filter: ImageFilter,
    render_size: OutputPin<TypedAtConstruction>,
    input: &str,
) -> Result<FunctionShader> {
    let shader = FunctionShader::of(graph, pin, read, filter)?;
    let uses = shader.fragment_stage_uses()?;
    if uses.is_empty() {
        return Ok(shader);
    }
    let consumer = format!("the particle rule's input `{input}`");
    if !read.leaf_type().is_image() {
        return Err(needs_the_fragment_stage_error(&uses, &consumer));
    }
    let mut bake = HirBake::new(read.clone())
        .with_internal_context(|| format!("baking {consumer}, which takes the render size"))?;
    bake.label = Some(format!("bake of {consumer}"));
    bake.function.connect(pin.require_producer()?)?;
    bake.render_size.connect(reference_frame_size(
        graph,
        render_size.try_typed::<DtyImageSize>()?,
    )?);
    let baked = graph.add_node(bake)?;
    let mut reading = InputPin::new_typed("baked", read.pin_type());
    reading.connect(baked)?;
    FunctionShader::of(graph, &reading, read, filter)
}

/// The size of the reference frame of the aspect of `render_size`: as wide as that aspect makes
/// it, [`REFERENCE_FRAME_HEIGHT_IN_PIXELS`] high.
fn reference_frame_size(
    graph: &mut IrGraph,
    render_size: OutputPin<DtyImageSize>,
) -> Result<OutputPin<DtyImageSize>> {
    let size = {
        let mut size = HirSplitImageSize::new();
        size.size.connect(render_size);
        graph.add_node(size)
    };
    let width = {
        let mut width = HirMathExpression::new(format!(
            "{REFERENCE_FRAME_HEIGHT_IN_PIXELS} * {{width}} / {{height}}"
        ));
        width.input_pin("width")?.connect(size.width)?;
        width.input_pin("height")?.connect(size.height)?;
        let width = graph.add_node(width);
        let mut whole = HirConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
        whole.conversion =
            ResolvedConversion::of_reading(WireReading::NumberToInteger(Rounding::Round));
        whole.input.connect(width)?;
        graph.add_node(whole)
    };
    let mut reference = HirImageSizeFromComponents::new();
    reference.width.connect(width);
    reference
        .height
        .connect(graph.add_node(HirConstant::new(IntegerValue(
            REFERENCE_FRAME_HEIGHT_IN_PIXELS.into(),
        ))));
    Ok(graph.add_node(reference))
}
