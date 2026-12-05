//! The functions wired into a rule's inputs: a function input's, which its code calls
//! (`image(q)`), and one lifted into a value input, which its code reads at the particle's
//! position. Each is composed into the kernels calling a stage that reads it, its single values
//! and its images arguments of the system's call, which the kernels bind - or, when it needs the
//! fragment stage no kernel has, baked first and read from its image.

use super::kernels::rule_input_name;
use crate::gpu_helpers::{
    FunctionLeaf, FunctionShader, HirBake, ImageFilter, LeafKind, needs_the_fragment_stage_error,
};
use crate::ir::{IrGraph, ValueFunctionType};
use crate::pin::{InputPin, OutputPin, TypedAtConstruction};
use runtime::UiNodePath;
use runtime::operations::prelude::DtyImageSize;
use slots::{Accepts, InputSlot, InputSlotContract, SlotId, SlotType};
use utils::{OptionExt, Result, internal_error};

/// The function wired into the run-time input `slot` of the rule placed by `rule`.
#[derive(Clone, Debug)]
pub struct RuleFunction {
    pub(crate) rule: UiNodePath,
    pub(crate) slot: SlotId,
    pub(crate) shader: FunctionShader,
    /// The type the rule reads it as: its function input's, or the value input's over the
    /// function's parameters.
    pub(crate) read: ValueFunctionType,
    pub(crate) application: RuleFunctionApplication,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RuleFunctionApplication {
    /// Into a function input, which the rule's code calls.
    Called,
    /// Into a value input, which the rule's code reads as a value: the function called at the
    /// particle's position, its one parameter.
    LiftedAtPosition,
}

impl RuleFunction {
    /// The prefix of its leaves' bindings in a kernel, the rule of index `rule_index` among the
    /// system's rules sorted by id: apart from every other input's, and named like its call's
    /// arguments ([`leaf_slot_id`]).
    pub(crate) fn leaf_prefix(&self, rule_index: usize) -> String {
        format!("{}_", rule_input_name(rule_index, &self.slot))
    }
}

/// The call's argument slot of `leaf`, a leaf of the function bound with `prefix`
/// ([`RuleFunction::leaf_prefix`]).
pub(super) fn leaf_slot_id(prefix: &str, leaf: &FunctionLeaf) -> Result<SlotId> {
    SlotId::new(format!("{prefix}{}", leaf.name))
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
/// baked at `render_size` - a function of a 2D position - and read from its image, `filter`
/// filtering both. A user error naming why it needs the fragment stage where nothing bakes it;
/// `input` names the input in it.
pub(super) fn resolve_function(
    graph: &mut IrGraph,
    pin: &InputPin<TypedAtConstruction>,
    read: &ValueFunctionType,
    filter: ImageFilter,
    render_size: Option<OutputPin<TypedAtConstruction>>,
    input: &str,
) -> Result<FunctionShader> {
    let shader = FunctionShader::of(graph, pin, read, filter)?;
    let uses = shader.fragment_stage_uses()?;
    if uses.is_empty() {
        return Ok(shader);
    }
    let consumer = format!("the particle rule's input `{input}`");
    let (Ok(mut bake), Some(render_size)) = (HirBake::new(read.clone()), render_size) else {
        return Err(needs_the_fragment_stage_error(&uses, &consumer));
    };
    // TODO(Particles) baked at the render size, a simulation reading it moves with the output's
    // resolution: at a resolution of the system's, from its footprint and the bounds it reads.
    bake.label = Some(format!("bake of {consumer}"));
    bake.function.connect(pin.require_producer()?)?;
    bake.render_size
        .connect(OutputPin::<DtyImageSize>::new(render_size.address));
    let baked = graph.add_node(bake)?;
    let mut reading = InputPin::new_typed("baked", read.pin_type());
    reading.connect(baked)?;
    FunctionShader::of(graph, &reading, read, filter)
}
