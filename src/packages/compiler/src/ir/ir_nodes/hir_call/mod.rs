use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::ir::{ValueFunctionType, placed_function_type};
use crate::pin::{
    InputPin, InputPinGroup, OutputPin, OutputPinSpec, OutputPins, PinType, StaticPinKind,
    TypedAtConstruction,
};
use crate::{BakeSetting, Callee, role_input};
use runtime::UiNodePath;
use runtime::operations::prelude::{
    DataType, DtyDuration, DtyEvent, DtyFrequency, DtyTimePoint, StaticValueType,
};
use slots::{
    AcceptedEncodings, BoundTypes, Carrier, ClockRole, Genericity, InheritedRole, InputSlot,
    InputSlotContract, Interface, OutputSlot, Role, ValueType,
};
use std::num::NonZeroU32;

mod crossing;
#[cfg(test)]
mod tests;
pub(crate) use crossing::ReturnedFunction;
use utils::{OptionExt, Result, internal_error};

/// How often a call steps its callee, at the rate `Rate` gives: the producer
/// a `HirCall` wires into its rate pin, or the value a UI sets. The rate is
/// read when the call is planned, so a scene input can drive it
/// (`runtime::operations::CallRate`, `272-Substepped Calls.md`).
#[derive(Debug, Clone, Copy, PartialEq, Hash)]
pub enum UpdateRate<Rate = OutputPin<DtyFrequency>> {
    /// Once per step of its caller.
    EveryFrame,
    /// Once per step of its caller, cut into substeps no longer than one
    /// period of the rate, a minimum rate; live, at most
    /// `max_substeps_per_frame` of them, each longer past it (`None`: as
    /// many as the frame takes).
    Min {
        rate: Rate,
        max_substeps_per_frame: Option<NonZeroU32>,
    },
    /// At the rate, each frame running the ticks due; live, at most
    /// `max_ticks_per_frame` of them (`None`: every one).
    Fixed {
        rate: Rate,
        max_ticks_per_frame: Option<NonZeroU32>,
    },
}

impl<Rate> UpdateRate<Rate> {
    /// How many substeps a call at a minimum rate runs at most in a live
    /// frame, unless told otherwise: a guard against an absurd rate only, the
    /// root's frame-delta cap already bounding them to `ceil(R / 20)`
    /// (`272-Substepped Calls.md`).
    const DEFAULT_MAX_SUBSTEPS_PER_FRAME: Option<NonZeroU32> = NonZeroU32::new(64);

    /// How many ticks a call at a fixed rate runs at most in a live frame,
    /// unless told otherwise.
    // TODO(Time) the cap is a guess: measure it.
    const DEFAULT_MAX_TICKS_PER_FRAME: Option<NonZeroU32> = NonZeroU32::new(4);

    /// A minimum rate running at most the default count of substeps per
    /// live frame.
    pub fn min_with_default_cap(rate: Rate) -> Self {
        Self::Min {
            rate,
            max_substeps_per_frame: Self::DEFAULT_MAX_SUBSTEPS_PER_FRAME,
        }
    }

    /// A fixed rate running at most the default count of ticks per live
    /// frame.
    pub fn fixed_with_default_cap(rate: Rate) -> Self {
        Self::Fixed {
            rate,
            max_ticks_per_frame: Self::DEFAULT_MAX_TICKS_PER_FRAME,
        }
    }

    /// `None` every frame.
    pub fn rate(&self) -> Option<&Rate> {
        match self {
            Self::EveryFrame => None,
            Self::Min { rate, .. } | Self::Fixed { rate, .. } => Some(rate),
        }
    }

    /// The same mode, its rate `convert`ed.
    pub fn map<T>(&self, convert: impl FnOnce(&Rate) -> T) -> UpdateRate<T> {
        match self {
            Self::EveryFrame => UpdateRate::EveryFrame,
            &Self::Min {
                ref rate,
                max_substeps_per_frame,
            } => UpdateRate::Min {
                rate: convert(rate),
                max_substeps_per_frame,
            },
            &Self::Fixed {
                ref rate,
                max_ticks_per_frame,
            } => UpdateRate::Fixed {
                rate: convert(rate),
                max_ticks_per_frame,
            },
        }
    }

    /// The parts of its caller's clock a call at this rate reads itself, to
    /// step its callee: what the graph placing it forwards to its clock
    /// pins.
    pub fn clock_roles(&self) -> Vec<ClockRole> {
        RatePins::new(self.map(|_| None))
            .input_pins()
            .iter()
            .filter_map(|pin| match pin.role()?.inherited()? {
                InheritedRole::Clock(role) => Some(*role),
                _ => None,
            })
            .collect()
    }
}

/// A call's pins of its rate, mirroring `runtime::operations::CallRate`.
#[derive(Debug, Clone, InputPinGroup)]
#[expect(
    clippy::large_enum_variant,
    reason = "a HirCall holds one, and its IrNode boxes the HirCall"
)]
pub(crate) enum RatePins {
    EveryFrame,
    Min {
        rate: InputPin<DtyFrequency>,
        /// A rate it steps at least at too: it substeps at the higher of the
        /// two (`HirCall::floor_min_rate`).
        floor: Option<InputPin<DtyFrequency>>,
        max_substeps_per_frame: Option<NonZeroU32>,
        current_time: InputPin<DtyTimePoint>,
        frame_delta: InputPin<DtyDuration>,
        frame_rate: InputPin<DtyFrequency>,
        time_jump: InputPin<DtyEvent>,
    },
    Fixed {
        rate: InputPin<DtyFrequency>,
        max_ticks_per_frame: Option<NonZeroU32>,
        current_time: InputPin<DtyTimePoint>,
        time_jump: InputPin<DtyEvent>,
    },
}

impl RatePins {
    /// The rate pin wired from the producer `update_rate` gives, if any, and
    /// the pins of the caller's clock its mode reads, each playing its role.
    fn new(update_rate: UpdateRate<Option<OutputPin<DtyFrequency>>>) -> Self {
        match update_rate {
            UpdateRate::EveryFrame => Self::EveryFrame,
            UpdateRate::Min {
                rate,
                max_substeps_per_frame,
            } => Self::Min {
                rate: rate_pin(rate),
                floor: None,
                max_substeps_per_frame,
                current_time: clock_pin(ClockRole::CurrentTime),
                frame_delta: clock_pin(ClockRole::FrameDelta),
                frame_rate: clock_pin(ClockRole::FrameRate),
                time_jump: clock_pin(ClockRole::TimeJump),
            },
            UpdateRate::Fixed {
                rate,
                max_ticks_per_frame,
            } => Self::Fixed {
                rate: rate_pin(rate),
                max_ticks_per_frame,
                current_time: clock_pin(ClockRole::CurrentTime),
                time_jump: clock_pin(ClockRole::TimeJump),
            },
        }
    }
}

/// A call's rate pin, wired from `producer` when there is one.
fn rate_pin(producer: Option<OutputPin<DtyFrequency>>) -> InputPin<DtyFrequency> {
    let mut pin = InputPin::new(own_pin_name("rate"));
    if let Some(producer) = producer {
        pin.connect(producer);
    }
    pin
}

/// The pin of the caller's clock playing `role`, named after it: a value,
/// a time or a duration in the nanoseconds a value holds.
fn clock_pin<T: StaticPinKind + StaticValueType>(role: ClockRole) -> InputPin<T> {
    let role = InheritedRole::Clock(role);
    InputPin::new_accepting_parts(
        own_pin_name(role.slot_id().as_str()),
        AcceptedEncodings::of_cpu_value(T::KIND),
    )
    .with_role(Role::Inherited(role))
}

/// The name of a call's own pin, `update_rate.<field>`: a slot id - which an
/// argument's pin is named after - holds no `.` (`slots::SlotId`), so the
/// two never collide.
fn own_pin_name(field: &str) -> String {
    format!("update_rate.{field}")
}

/// A call of a unit compiled on its own - a scene placed in a graph - with
/// one input pin per input slot of its callee and one output per output
/// slot, wired like any HirNode's, a Bundle slot included. Its callee compiles
/// when the graph holding the call does, in a task of its own; codegen then
/// links the callee's executable into the one being built: its functions are
/// added once whatever calls them, and each call keeps its own state. See
/// `224-Scenes as Called Functions.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirCall {
    pub label: String,
    /// Its call site, if a UiNode placed it: the call's identity across
    /// recompiles, its outermost UiNode the one its callee's errors, warnings
    /// and costs point at (`OpCall::call_site`).
    pub call_site: Option<UiNodePath>,
    /// Whether a composition reading a function it returns reads it baked (`worth_baking`): the
    /// switch of the UiNode placing it, wherever what that UiNode outputs is read.
    pub bake_setting: BakeSetting,
    #[hir_node(callees)]
    callee: Callee,
    arguments: Vec<InputPin<TypedAtConstruction>>,
    /// One per output of its callee, in order.
    outputs: Vec<OutputPinSpec>,
    /// The role each output plays, in the same order.
    output_roles: Vec<Option<Role>>,
    /// Each argument sharing its encoding with an earlier one
    /// (`LeafInput::same_encoding_as`), and that one, by pin name: the
    /// compiler converts it to what that one receives.
    shared_encodings: Vec<(String, String)>,
    /// Its rate pin, and the parts of the caller's clock its rate reads
    /// (`UpdateRate::clock_roles`), which the graph it is added to forwards.
    #[hir_node(pin_group)]
    update_rate: RatePins,
}

impl HirCall {
    /// A call of `callee`, whose entry function takes and returns what
    /// `interface` declares, its generic slots bound as `bound_types` says (the
    /// callee compiled for those types), one input pin per input and one
    /// output per output, each named after its slot, stepping it at
    /// `update_rate`, its rate pin wired from the producer it gives.
    pub fn new(
        label: impl Into<String>,
        interface: &Interface,
        bound_types: &BoundTypes,
        callee: Callee,
        update_rate: UpdateRate,
    ) -> Result<Self> {
        // A scene called on each row is compiled into the callee: no argument.
        let arguments = (interface.inputs.iter())
            .filter(|slot| !slot.contract.is_called_on_rows())
            .map(|slot| argument_pin(slot, bound_types))
            .collect::<Result<_>>()?;
        let outputs = interface
            .outputs
            .iter()
            .map(|slot| callee_output_spec(interface, slot, bound_types))
            .collect::<Result<_>>()?;
        let output_roles = interface
            .outputs
            .iter()
            .map(|slot| slot.contract.role.clone())
            .collect();
        let shared_encodings = interface
            .inputs
            .iter()
            .filter_map(|slot| {
                let leader = slot.contract.leaf()?.same_encoding_as.as_ref()?;
                Some((slot.contract.id.to_string(), leader.to_string()))
            })
            .collect();
        Ok(Self {
            label: label.into(),
            call_site: None,
            bake_setting: BakeSetting::default(),
            callee,
            arguments,
            outputs,
            output_roles,
            shared_encodings,
            update_rate: RatePins::new(update_rate.map(|&rate| Some(rate))),
        })
    }

    /// Makes its minimum rate at least what `floor` gives, taken each
    /// frame: it substeps at the higher of the two, so its rate stays live
    /// while never going below `floor`. Errs on a call at no minimum rate.
    pub fn floor_min_rate(&mut self, floor: OutputPin<DtyFrequency>) -> Result<()> {
        let RatePins::Min { floor: pin, .. } = &mut self.update_rate else {
            return Err(internal_error!(
                "only a call at a minimum rate has a floor to its rate"
            ));
        };
        let mut floor_pin = InputPin::new(own_pin_name("floor"));
        floor_pin.connect(floor);
        *pin = Some(floor_pin);
        Ok(())
    }

    pub fn updates_every_frame(&self) -> bool {
        matches!(self.update_rate, RatePins::EveryFrame)
    }

    pub(crate) fn rate_pins(&self) -> &RatePins {
        &self.update_rate
    }

    pub fn callee(&self) -> &Callee {
        &self.callee
    }

    pub fn arguments(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.arguments
    }

    /// Passes `role`, which `producer` gives: a role its callee compiled to read beyond what it
    /// passes - after its other arguments where its interface does not list it, through the
    /// argument playing it shorter (an audio window) where it does.
    pub(crate) fn pass_role(
        &mut self,
        role: &InheritedRole,
        producer: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        match self.widen_role_argument(role) {
            Some(argument) => argument.connect(producer),
            None => self.add_role_argument(role).connect(producer),
        }
    }

    /// Its argument playing `role` shorter, made to play it whole; `None` when none plays it.
    pub(crate) fn widen_role_argument(
        &mut self,
        role: &InheritedRole,
    ) -> Option<&mut InputPin<TypedAtConstruction>> {
        let argument = self
            .arguments
            .iter_mut()
            .find(|argument| argument.plays(role))?;
        argument.role = Some(Role::Inherited(role.clone()));
        Some(argument)
    }

    /// Its argument playing `role`, added after the others, unwired: what [`Self::pass_role`]
    /// wires, and what a call made per row leaves unwired, wiring its own pin instead
    /// (`HirForEachRow`).
    pub(crate) fn add_role_argument(
        &mut self,
        role: &InheritedRole,
    ) -> &mut InputPin<TypedAtConstruction> {
        self.arguments.push(role_input(role));
        let last = self.arguments.len() - 1;
        &mut self.arguments[last]
    }

    /// The role each of its outputs plays, in order.
    pub(crate) fn output_roles(&self) -> &[Option<Role>] {
        &self.output_roles
    }

    /// The argument named `argument` shares the encoding of the one this
    /// names, an earlier one.
    pub(crate) fn shares_encoding_with(&self, argument: &str) -> Option<&str> {
        self.shared_encodings
            .iter()
            .find_map(|(follower, leader)| (follower == argument).then_some(leader.as_str()))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.outputs.clone()
    }
}

/// A call no function crosses is atomic; one a function crosses is specialized for it
/// (`crossing.rs`).
impl TypedHirNode for HirCall {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        if self.crosses_functions() {
            return self.expand_crossing(graph);
        }
        Ok(graph.add_atomic(self))
    }
}

impl IntoIrNode for HirCall {
    fn into_node(self) -> IrNode {
        IrNode::Call(Box::new(self))
    }
}

/// The output a call gives for `slot`, an output of `interface`, and what each of its parts
/// produces, at a placement binding its generic slots `bound_types`: for one its code computes,
/// the function it computes there ([`placed_function_type`]), as the ValueFunction it places does.
pub fn callee_output_spec(
    interface: &Interface,
    slot: &OutputSlot,
    bound_types: &BoundTypes,
) -> Result<OutputPinSpec> {
    let id = slot.contract.id.as_str();
    let code = (slot.contract.leaf_in(bound_types.dimension()))
        .zip(slot.contract.bound_code_encoding(bound_types)?);
    if let Some((leaf, encoding)) = code {
        let applied = interface.applied_inputs(bound_types);
        let function = if applied.is_empty() {
            let bound = slot.contract.bound_type(bound_types)?;
            let bound = bound.as_leaf().unwrap_or(&leaf.slot_type);
            ValueFunctionType::of_code(bound, encoding)?
        } else {
            let declared = ValueFunctionType {
                encoding,
                form: leaf.slot_type.form().clone(),
            };
            placed_function_type(&declared, &applied)?
        };
        return Ok(OutputPinSpec::new(id, function.pin_type()));
    }
    let bound_type = interface.placed_output_type(&slot.contract, bound_types)?;
    Ok(OutputPinSpec::new(id, DataType::Slot(bound_type))
        .with_produces(slot.contract.bound_leaf_produces(bound_types)?))
}

/// The type of what takes the input `contract` at a placement binding `bound_types`: data, or for
/// an input whose code calls what it reads ([`Carrier::Code`], a Brick's) the function its code
/// calls - of its own type, of the parameters of a function lifted into it, or the function read
/// by the domain rule ([`ValueFunctionType::applied`]), as the ValueFunction it places reads it.
pub fn input_pin_type(contract: &InputSlotContract, bound_types: &BoundTypes) -> Result<PinType> {
    let dimension = bound_types.dimension();
    let bound_type = contract.bound_type(bound_types)?;
    // An Enum's holds its option, as data, which code reads by its number.
    let read = match contract.leaf_in(dimension) {
        Some(read)
            if read.carrier() == Carrier::Code
                && *read.slot_type.value_type() != ValueType::Enum =>
        {
            read
        }
        Some(_) | None => return Ok(DataType::Slot(bound_type).into()),
    };
    let encoding = (contract.bound_code_encoding(bound_types)?).with_internal_context(|| {
        format!("`{}`, read by code, declares no one encoding", contract.id)
    })?;
    let function = match contract.applied_at(bound_types) {
        Some(applied) => ValueFunctionType::applied(
            &ValueFunctionType {
                encoding,
                form: read.slot_type.form().clone(),
            },
            &applied,
        )?,
        // A generic input reads the type it is bound to, in its encoding.
        None => {
            ValueFunctionType::of_code(bound_type.as_leaf().unwrap_or(&read.slot_type), encoding)?
        }
    };
    Ok(function.pin_type())
}

/// The pin a call takes the input `slot` of its callee through, at a placement binding its generic
/// slots `bound_types` - and the parameter its callee declares for it
/// (`HirGraph::declare_parameters`): its type, label, role, encodings and default, read in the
/// dimension bound.
pub fn argument_pin(
    slot: &InputSlot,
    bound_types: &BoundTypes,
) -> Result<InputPin<TypedAtConstruction>> {
    let mut pin = InputPin::new_typed(
        slot.contract.id.as_str(),
        input_pin_type(&slot.contract, bound_types)?,
    );
    let fields = slot.fields(bound_types.dimension());
    pin.label = fields.label.clone();
    pin.description = fields.description.clone();
    pin.role = slot.contract.role.clone();
    pin.accepts = slot.contract.bound_leaf_accepts(bound_types)?;
    // A generic Bundle's members its contract does not list take what arrives, as it arrives.
    if slot.contract.generic == Some(Genericity::Subtype) {
        pin = pin.with_part_accepts(AcceptedEncodings::Any);
    }
    if let Some(default) = &fields.default {
        let in_dimension = slot
            .contract
            .value_in_bound_dimension(default, bound_types)?;
        pin.default = Some(in_dimension.unwrap_or_else(|| default.clone()));
        pin.editing_spec = fields.editing_spec.clone();
    }
    Ok(pin)
}
