use crate::Callee;
use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, OutputPins, StaticPinKind, TypedAtConstruction};
use runtime::NodeId;
use runtime::operations::prelude::{DataType, DtyDuration, DtyEvent, DtyFrequency, DtyTimePoint};
use slots::{BoundTypes, ClockRole, InheritedRole, InputSlot, Interface, OutputSlot, Role};
use std::num::NonZeroU32;
use utils::{Error, OptionExt, Result};

/// How often a call steps its callee: its mode, the rate itself coming on the
/// call's rate pin (`DtnCall::rate_pin`), read at run time
/// (`runtime::operations::CallRate`). A UI presents "every frame, at least R
/// Hz" as an option of "every frame" (`272-Substepped Calls.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpdateRate {
    /// Once per step of its caller.
    EveryFrame,
    /// Once per step of its caller, in substeps of at most one over the rate.
    AtLeast,
    /// At the rate, each frame running the ticks due; live, at most
    /// `max_ticks_per_frame` of them (`None`: every one).
    Fixed {
        max_ticks_per_frame: Option<NonZeroU32>,
    },
}

impl UpdateRate {
    /// A fixed rate running at most 4 ticks per live frame.
    // TODO(Time) the cap is a guess: measure it.
    pub const FIXED: Self = Self::Fixed {
        max_ticks_per_frame: NonZeroU32::new(4),
    };

    /// The parts of its caller's clock a call at this rate reads itself, to
    /// step its callee: what the graph placing it forwards to its clock
    /// pins.
    pub fn clock_roles(&self) -> &'static [ClockRole] {
        match self {
            Self::EveryFrame => &[],
            Self::AtLeast => &[
                ClockRole::CurrentTime,
                ClockRole::FrameDelta,
                ClockRole::FrameRate,
                ClockRole::TimeJump,
            ],
            Self::Fixed { .. } => &[ClockRole::CurrentTime, ClockRole::TimeJump],
        }
    }
}

/// A call of a unit compiled on its own - a scene placed in a graph - with
/// one input pin per input slot of its callee and one output per output
/// slot, wired like any DataNode's, a Bundle slot included. Its callee compiles
/// when the graph holding the call does, in a task of its own; codegen then
/// links the callee's module into the one being built: its functions are
/// added once whatever calls them, and each call keeps its own state. See
/// `224-Scenes as Called Functions.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnCall {
    pub label: String,
    /// The UiNode that placed it, if one did: what its callee's state is kept
    /// under, across a recompile, and what its callee's errors and warnings
    /// point at.
    pub placed_by: Option<NodeId>,
    callee: Callee,
    arguments: Vec<InputPin<TypedAtConstruction>>,
    /// One per output of its callee, in order.
    outputs: Vec<OutputPinSpec>,
    /// The role each output plays, in the same order.
    output_roles: Vec<Option<Role>>,
    /// Each argument sharing its encoding with an earlier one
    /// (`SimpleInput::same_encoding_as`), and that one, by pin name: the
    /// compiler converts it to what that one receives.
    shared_encodings: Vec<(String, String)>,
    update_rate: UpdateRate,
    /// The rate, but every frame: what must be wired.
    #[data_node(no_setter)]
    rate: Option<InputPin<DtyFrequency>>,
    /// The parts of the caller's clock its rate reads
    /// (`UpdateRate::clock_roles`), which the graph it is added to forwards.
    #[data_node(no_setter)]
    rate_current_time: Option<InputPin<DtyTimePoint>>,
    #[data_node(no_setter)]
    rate_frame_delta: Option<InputPin<DtyDuration>>,
    #[data_node(no_setter)]
    rate_frame_rate: Option<InputPin<DtyFrequency>>,
    #[data_node(no_setter)]
    rate_time_jump: Option<InputPin<DtyEvent>>,
}

impl DtnCall {
    /// `error`, attached to the UiNode that placed the call, if one did:
    /// what a UI points at.
    pub(crate) fn attach_to_placing_node(&self, error: Error) -> Error {
        match self.placed_by {
            Some(node) => error.attach(node),
            None => error,
        }
    }

    /// A call of `callee`, whose entry function takes and returns what
    /// `interface` declares, its generic slots bound as `bound_types` says (the
    /// callee compiled for those types), one input pin per input and one
    /// output per output, each named after its slot, stepping it at
    /// `update_rate`.
    pub fn new(
        label: impl Into<String>,
        interface: &Interface,
        bound_types: &BoundTypes,
        callee: Callee,
        update_rate: UpdateRate,
    ) -> Result<Self> {
        let arguments = interface
            .inputs
            .iter()
            .map(|slot| argument_pin(slot, bound_types))
            .collect::<Result<_>>()?;
        let outputs = interface
            .outputs
            .iter()
            .map(|slot| output_spec(slot, bound_types))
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
                let leader = slot.contract.simple()?.same_encoding_as.as_ref()?;
                Some((slot.contract.id.to_string(), leader.to_string()))
            })
            .collect();
        Ok(Self {
            label: label.into(),
            placed_by: None,
            callee,
            arguments,
            outputs,
            output_roles,
            shared_encodings,
            update_rate,
            rate: match update_rate {
                UpdateRate::EveryFrame => None,
                UpdateRate::AtLeast | UpdateRate::Fixed { .. } => Some(InputPin::new(RATE_PIN)),
            },
            rate_current_time: clock_pin(update_rate, ClockRole::CurrentTime),
            rate_frame_delta: clock_pin(update_rate, ClockRole::FrameDelta),
            rate_frame_rate: clock_pin(update_rate, ClockRole::FrameRate),
            rate_time_jump: clock_pin(update_rate, ClockRole::TimeJump),
        })
    }

    pub fn update_rate(&self) -> UpdateRate {
        self.update_rate
    }

    /// The pin its rate is wired into, but every frame.
    pub fn rate_pin(&mut self) -> Result<&mut InputPin<DtyFrequency>> {
        self.rate.as_mut().with_internal_context(|| {
            format!("'{}' updates every frame: it has no rate", self.label)
        })
    }

    /// Its rate pin, and the pins of the caller's clock its rate reads, by
    /// role (`UpdateRate::clock_roles`): `None` for one it does not read.
    pub(crate) fn rate_pins(&self) -> RatePins<'_> {
        RatePins {
            rate: self.rate.as_ref(),
            current_time: self.rate_current_time.as_ref(),
            frame_delta: self.rate_frame_delta.as_ref(),
            frame_rate: self.rate_frame_rate.as_ref(),
            time_jump: self.rate_time_jump.as_ref(),
        }
    }

    pub fn callee(&self) -> &Callee {
        &self.callee
    }

    pub fn arguments(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.arguments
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

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.outputs.clone()
    }
}

impl TypedDataNode for DtnCall {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnCall {
    fn into_node(self) -> IrNode {
        IrNode::Call(Box::new(self))
    }
}

/// What a call's rate pin is named.
const RATE_PIN: &str = "update_rate";

/// The pins of a call's rate (`DtnCall::rate_pins`).
pub(crate) struct RatePins<'a> {
    pub rate: Option<&'a InputPin<DtyFrequency>>,
    pub current_time: Option<&'a InputPin<DtyTimePoint>>,
    pub frame_delta: Option<&'a InputPin<DtyDuration>>,
    pub frame_rate: Option<&'a InputPin<DtyFrequency>>,
    pub time_jump: Option<&'a InputPin<DtyEvent>>,
}

/// The pin of the caller's clock playing `role`, when a call at
/// `update_rate` reads it, named after it.
fn clock_pin<T: StaticPinKind>(update_rate: UpdateRate, role: ClockRole) -> Option<InputPin<T>> {
    update_rate.clock_roles().contains(&role).then(|| {
        let role = InheritedRole::Clock(role);
        InputPin::new(format!("rate_{}", role.slot_id())).with_role(Role::Inherited(role))
    })
}

/// The output a call gives for `slot`, and what each of its parts produces,
/// at a placement binding its generic slots `bound_types`.
fn output_spec(slot: &OutputSlot, bound_types: &BoundTypes) -> Result<OutputPinSpec> {
    Ok(OutputPinSpec::new(
        slot.contract.id.as_str(),
        DataType::Slot(slot.contract.bound_type(bound_types)?),
    )
    .with_produces(slot.contract.bound_leaf_produces(bound_types)?))
}

fn argument_pin(
    slot: &InputSlot,
    bound_types: &BoundTypes,
) -> Result<InputPin<TypedAtConstruction>> {
    let mut pin = InputPin::new_typed(
        slot.contract.id.as_str(),
        DataType::Slot(slot.contract.bound_type(bound_types)?),
    );
    pin.label = slot.label.clone();
    pin.description = slot.description.clone();
    pin.role = slot.contract.role.clone();
    pin.accepts = slot.contract.bound_leaf_accepts(bound_types)?;
    if let Some(default) = &slot.default {
        pin.default = Some(default.clone());
        pin.editing_spec = slot.editing_spec.clone();
    }
    Ok(pin)
}
