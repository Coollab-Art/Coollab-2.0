//! The functions wired into a rule's inputs: a function input's, which its code calls
//! (`image(q)`), and one lifted into a value input, which its code reads at the particle's
//! position. Each is composed into the kernels calling a stage that reads it, its single values,
//! its images and its Tables arguments of the system's call, which the kernels bind - or, when it needs the
//! fragment stage no kernel has, sampled from the image it is baked into (`HirStored`).

use super::kernels::rule_input_name;
use crate::gpu_helpers::{
    BakeReader, FunctionLeaf, FunctionShader, ImageFilter, LeafKind, LeafNames,
    needs_the_fragment_stage_error, reference_footprint,
};
use crate::ir::*;
use crate::pin::{InputPin, InputPinGroup, OutputPin, PinType, TypedAtConstruction};
use crate::worth_baking::{BakeQuestion, worth_baking};
use runtime::UiNodePath;
use runtime::operations::prelude::*;
use slots::prelude::NumberValue;
use slots::{
    AcceptedEncodings, Bounds, BundleContract, Dilation, FOOTPRINT_PLACEHOLDER, InputSlot,
    InputSlotContract, ResolutionSource, SlotId, SlotType, StorageRequirement, ValueType,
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
        LeafKind::Image(accepts) => {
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

/// How far from a particle's position its rule calls the function wired into one of its inputs:
/// what a bake of that function covers.
pub(super) struct FunctionDilation<'a> {
    /// As the rule declares it; `None` where it declares nothing, at the position only.
    pub(super) bounds: Option<&'a Bounds>,
    /// What gives the rule's single value input of an id a `dilate` names.
    pub(super) value_of: &'a dyn Fn(&str) -> Result<OutputPin<TypedAtConstruction>>,
}

/// What is wired into `pin`, called as `read`: composed as it is when it runs in any stage, else,
/// a function of a 2D position, sampled from the image it is baked into at one texel per
/// footprint of the kernels (`ResolutionSource::HostFootprint`), so a simulation reading it
/// behaves the same at every output resolution, over the frame grown by as far as `dilation` says
/// the rule calls it from a particle; `filter` filtering the images it reads. A user error naming
/// why it needs the fragment stage where nothing bakes it; `input` names the input in it.
pub(super) fn resolve_function(
    graph: &mut IrGraph,
    pin: &InputPin<TypedAtConstruction>,
    read: &ValueFunctionType,
    filter: ImageFilter,
    input: &str,
    dilation: &FunctionDilation,
) -> Result<FunctionShader> {
    let reader = BakeReader::without_grid();
    let shader = FunctionShader::of(graph, pin, read, filter, &reader)?;
    let uses = shader.fragment_stage_uses()?;
    let decision = worth_baking(&BakeQuestion {
        needs_fragment_stage: !uses.is_empty(),
        ..BakeQuestion::composed_once()
    });
    if !decision.baked {
        return Ok(shader);
    }
    // Baked whatever it costs: its cost is never weighed.
    graph.record_bake(pin.require_producer()?.address, 1., 0., decision);
    let input = format!("the particle rule's input `{input}`");
    if !read.leaf_type().is_image() {
        return Err(needs_the_fragment_stage_error(&uses, &input));
    }
    let baked = {
        let mut storage =
            StorageRequirement::new(filter.storage_formats(), ResolutionSource::HostFootprint);
        storage.dilation = match dilation.bounds {
            None | Some(Bounds::AtThePoint) => Dilation::AtItsPoints,
            Some(Bounds::Dilate(_)) => Dilation::FromInput(SlotId::new("dilation")?),
            Some(Bounds::Unbounded) => Dilation::Unbounded,
        };
        let image_type = DataType::Slot(SlotType::Leaf(read.leaf_type()));
        let mut baked = HirStored::new(image_type, AcceptedEncodings::Any, storage)?;
        baked.label = Some(input);
        baked.image.connect(pin.require_producer()?)?;
        if let (Some(Bounds::Dilate(expression)), Some(pin)) =
            (dilation.bounds, baked.dilation.as_mut())
        {
            pin.connect(add_dilation_expression(
                graph,
                expression,
                dilation.value_of,
            )?);
        }
        graph.add_node(baked)
    };
    let mut reading = InputPin::new_typed("baked", read.pin_type());
    reading.connect(baked)?;
    FunctionShader::of(graph, &reading, read, filter, &reader)
}

/// Adds the distance `expression` gives, in the scene's units: a math expression of the rule's
/// single values (`value_of` gives each, a Length read as its number of scene units) and of the
/// footprint of its kernels.
fn add_dilation_expression(
    graph: &mut IrGraph,
    expression: &str,
    value_of: &dyn Fn(&str) -> Result<OutputPin<TypedAtConstruction>>,
) -> Result<OutputPin<DtyNumber>> {
    let mut dilation = HirMathExpression::new(expression);
    dilation.label = Some(format!("how far `{expression}` reaches"));
    for pin in dilation.input_pins_mut() {
        if pin.name() == FOOTPRINT_PLACEHOLDER {
            pin.connect(graph.add_node(HirConstant::new(NumberValue(reference_footprint()))))?;
            continue;
        }
        let value = value_of(pin.name())?;
        let PinType::Data(data_type) = value.pin_type() else {
            return Err(internal_error!(
                "a dilation reads `{}`, which is no single value",
                pin.name()
            ));
        };
        if data_type.as_slot().and_then(SlotType::single_value_type) == Some(&ValueType::Length) {
            let mut as_number = HirConvertTo::<DtyNumber>::new_from(data_type);
            as_number.input.connect(value)?;
            pin.connect(graph.add_node(as_number))?;
        } else {
            pin.connect(value)?;
        }
    }
    Ok(graph.add_node(dilation))
}
