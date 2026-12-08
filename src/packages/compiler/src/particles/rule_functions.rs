//! The functions wired into a rule's inputs: a function input's, which its code calls
//! (`image(q)`), and one lifted into a value input, which its code reads at the particle's
//! position. Each is composed into the kernels calling a stage that reads it, its single values,
//! its images and its Tables arguments of the system's call, which the kernels bind - or, when it needs the
//! fragment stage no kernel has, sampled from the image it is baked into (`HirStored`).

use super::kernels::rule_input_name;
use crate::gpu_helpers::{
    BakeReader, FunctionDilation, FunctionLeaf, FunctionShader, ImageFilter, LeafKind, LeafNames,
    needs_the_fragment_stage_error,
};
use crate::ir::*;
use crate::pin::{InputPin, TypedAtConstruction};
use runtime::UiNodePath;
use slots::{
    AcceptedEncodings, BundleContract, InputSlot, InputSlotContract, SlotId, SlotType,
    StorageRequirement,
};
use utils::{OptionExt, Result, internal_error, unsupported_error};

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
/// what the function reads it as, stored as a texture `filter` samples; a Table as it is, a
/// generic input its call binds to it (`HirParticleSystem`), packed by the kernels binding it.
pub(super) fn leaf_slot(id: SlotId, leaf: &FunctionLeaf, filter: ImageFilter) -> Result<InputSlot> {
    let produced = || {
        let SlotType::Leaf(produced) = (leaf.producer.pin_type().slot_type())
            .with_internal_context(|| format!("the leaf `{}` is no data", leaf.name))?
        else {
            return Err(internal_error!("the leaf `{}` is a Bundle", leaf.name));
        };
        Ok(produced)
    };
    let contract = match &leaf.kind {
        LeafKind::Value { .. } => {
            let produced = produced()?;
            let accepts = AcceptedEncodings::of_cpu_value(*produced.value_type());
            InputSlotContract::new(id, produced, accepts)
        }
        LeafKind::ImageData(accepts) => {
            let storage = StorageRequirement::native(filter.storage_formats());
            InputSlotContract::new(id, produced()?, accepts.clone()).with_storage(storage)
        }
        LeafKind::Rows { .. } => {
            InputSlotContract::bundle(id, BundleContract::new(Vec::new(), true)?).generic()
        }
        // TODO(Color) bind it as `FunctionShader::plug_bindings` does, its flags computed for the
        // kernel's uniform.
        LeafKind::ConversionFlags { .. } => {
            return Err(unsupported_error!(
                "a particle rule reading an image whose encoding is known only at runtime in a space chosen at runtime"
            ));
        }
    };
    Ok(InputSlot::new(contract))
}

/// What is wired into `pin`, called as `read`, composed into a particle rule's kernels: as it is
/// where it runs in any stage, else read baked by the one rule (`BakeDecision::NeedsFragmentStage`),
/// at one texel per footprint of the kernels over the frame grown as far as `dilation` says the
/// rule calls it from a particle (`ReaderPoints::Particles`); `filter` filtering the images it
/// reads. A user error naming why it needs the fragment stage where nothing can bake it - a
/// function of no grid; `input` names the input in it.
pub(super) fn resolve_function(
    graph: &mut IrGraph,
    pin: &InputPin<TypedAtConstruction>,
    read: &ValueFunctionType,
    filter: ImageFilter,
    input: &str,
    dilation: &FunctionDilation,
) -> Result<FunctionShader> {
    let shader = FunctionShader::of(
        graph,
        pin,
        read,
        filter,
        &BakeReader::particle_kernel(dilation),
    )?;
    let uses = shader.fragment_stage_uses()?;
    if !uses.is_empty() {
        let input = format!("the particle rule's input `{input}`");
        return Err(needs_the_fragment_stage_error(&uses, &input));
    }
    Ok(shader)
}
