use crate::Callee;
use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, OutputPins, StaticPinKind, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyEvent, DtyTimePoint};
use runtime::operations::{AuthoredId, TickRate, UpdateRate};
use slots::{BoundTypes, ClockRole, InheritedRole, InputSlot, Interface, OutputSlot, Role};
use utils::Result;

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
    pub placed_by: Option<AuthoredId>,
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
    /// `Some` at a fixed rate, with the two clock pins below: the caller's
    /// clock its ticks are scheduled on, which the graph it is added to
    /// forwards.
    tick_rate: Option<TickRate>,
    #[data_node(no_setter)]
    rate_current_time: Option<InputPin<DtyTimePoint>>,
    #[data_node(no_setter)]
    rate_time_jump: Option<InputPin<DtyEvent>>,
}

impl DtnCall {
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
            tick_rate: None,
            rate_current_time: None,
            rate_time_jump: None,
        }
        .with_update_rate(update_rate))
    }

    fn with_update_rate(self, update_rate: UpdateRate) -> Self {
        match update_rate {
            UpdateRate::EveryFrame => self,
            UpdateRate::Fixed(rate) => Self {
                tick_rate: Some(rate),
                rate_current_time: Some(clock_pin("rate_current_time", ClockRole::CurrentTime)),
                rate_time_jump: Some(clock_pin("rate_time_jump", ClockRole::TimeJump)),
                ..self
            },
        }
    }

    /// At a fixed rate, the rate and the clock its ticks are scheduled on:
    /// its current time and its jump.
    pub(crate) fn fixed_rate(
        &self,
    ) -> Option<(TickRate, &InputPin<DtyTimePoint>, &InputPin<DtyEvent>)> {
        Some((
            self.tick_rate?,
            self.rate_current_time.as_ref()?,
            self.rate_time_jump.as_ref()?,
        ))
    }

    pub fn callee(&self) -> &Callee {
        &self.callee
    }

    pub fn arguments(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.arguments
    }

    /// What it is made of, for a `DtnForEachRow` making it once per row:
    /// its callee, its arguments, and each output with the role it plays.
    /// `None` at a fixed rate, which a call made per row does not keep.
    pub(crate) fn into_parts(self) -> Option<CallParts> {
        if self.tick_rate.is_some() {
            return None;
        }
        Some(CallParts {
            label: self.label,
            placed_by: self.placed_by,
            callee: self.callee,
            arguments: self.arguments,
            outputs: self.outputs.into_iter().zip(self.output_roles).collect(),
        })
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

/// A `DtnCall` taken apart (`DtnCall::into_parts`).
pub(crate) struct CallParts {
    pub label: String,
    pub placed_by: Option<AuthoredId>,
    pub callee: Callee,
    pub arguments: Vec<InputPin<TypedAtConstruction>>,
    pub outputs: Vec<(OutputPinSpec, Option<Role>)>,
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

fn clock_pin<T: StaticPinKind>(name: &str, role: ClockRole) -> InputPin<T> {
    InputPin::new(name).with_role(Role::Inherited(InheritedRole::Clock(role)))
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
    if let Some(editing) = &slot.editing_spec {
        pin.metadata = Some(editing.clone());
    }
    Ok(pin)
}
