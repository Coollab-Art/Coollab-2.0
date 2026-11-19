use crate::Callee;
use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, OutputPins, StaticPinKind, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyEvent, DtyTimePoint};
use runtime::operations::{AuthoredId, TickRate, UpdateRate};
use slots::{ClockRole, InheritedRole, InputSlot, Interface, OutputSlot, Role};

/// A call of a unit compiled on its own - a scene placed in a graph - with
/// one input pin per input slot of its callee and one output per output
/// slot, wired like any node's. A Bundle slot is one pin, lowered to one
/// parameter or function output per simple part (`SlotType::leaves`), the
/// argument's parts picked from its producer's by member
/// (`SlotType::leaves_standing_for`). Its callee compiles when the graph
/// holding the call does, in a
/// task of its own; codegen then links the callee's module into the one
/// being built: its functions are added once whatever calls them, and each
/// call keeps its own state. See `224-Scenes as Called Functions.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnCall {
    pub label: String,
    /// The node that placed it, if one did: what its callee's state is kept
    /// under, across a recompile, and what its callee's errors and warnings
    /// point at.
    pub placed_by: Option<AuthoredId>,
    callee: Callee,
    arguments: Vec<InputPin<TypedAtConstruction>>,
    /// One per output of its callee, in order.
    outputs: Vec<OutputPinSpec>,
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
    /// `interface` declares, one input pin per input and one output per
    /// output, each named after its slot, stepping it at `update_rate`.
    pub fn new(
        label: impl Into<String>,
        interface: &Interface,
        callee: Callee,
        update_rate: UpdateRate,
    ) -> Self {
        Self {
            label: label.into(),
            placed_by: None,
            callee,
            arguments: interface.inputs.iter().map(argument_pin).collect(),
            outputs: interface.outputs.iter().map(output_spec).collect(),
            tick_rate: None,
            rate_current_time: None,
            rate_time_jump: None,
        }
        .with_update_rate(update_rate)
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

fn clock_pin<T: StaticPinKind>(name: &str, role: ClockRole) -> InputPin<T> {
    InputPin::new(name).with_role(Role::Inherited(InheritedRole::Clock(role)))
}

/// The output a call gives for `slot`, and what each of its parts produces.
fn output_spec(slot: &OutputSlot) -> OutputPinSpec {
    OutputPinSpec::new(
        slot.contract.id.as_str(),
        DataType::Slot(slot.contract.slot_type()),
    )
    .with_produces(slot.contract.leaf_produces())
}

fn argument_pin(slot: &InputSlot) -> InputPin<TypedAtConstruction> {
    let mut pin = InputPin::new_typed(
        slot.contract.id.as_str(),
        DataType::Slot(slot.contract.slot_type()),
    );
    pin.label = slot.label.clone();
    pin.description = slot.description.clone();
    pin.role = slot.contract.role.clone();
    pin.accepts = slot.contract.leaf_accepts();
    if let Some(editing) = &slot.editing_spec {
        pin.metadata = Some(editing.clone());
    }
    pin
}
