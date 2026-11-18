use crate::Callee;
use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyEvent, DtyTimePoint};
use runtime::operations::{AuthoredId, UpdateRate};
use slots::{ClockRole, InheritedRole, InputSlot, Interface, Role};
use utils::{Result, internal_error};

/// A call of a unit compiled on its own - a scene placed in a graph - with
/// one input pin per parameter of its entry function, wired like any
/// node's. Its callee compiles when the graph holding the call does, in a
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
    output: OutputPinSpec,
    update_rate: UpdateRate,
    /// At a fixed rate, the caller's clock its ticks are scheduled on.
    #[data_node(no_setter)]
    rate_current_time: Option<InputPin<DtyTimePoint>>,
    #[data_node(no_setter)]
    rate_time_jump: Option<InputPin<DtyEvent>>,
}

impl DtnCall {
    /// A call of `callee`, whose entry function takes and returns what
    /// `interface` declares, one pin per input named after its slot. Errs
    /// unless it declares exactly one output.
    pub fn new(label: impl Into<String>, interface: &Interface, callee: Callee) -> Result<Self> {
        let [output] = interface.outputs.as_slice() else {
            return Err(internal_error!(
                "a call has one output, but the scene declares {}",
                interface.outputs.len()
            ));
        };
        Ok(Self {
            label: label.into(),
            placed_by: None,
            callee,
            arguments: interface.inputs.iter().map(argument_pin).collect(),
            output: OutputPinSpec::new(
                output.contract.id.as_str(),
                DataType::Slot(output.contract.slot_type.clone()),
            ),
            update_rate: UpdateRate::EveryFrame,
            rate_current_time: None,
            rate_time_jump: None,
        })
    }

    /// Steps its callee at `rate`; at a fixed one, on the clock its pins of
    /// that role give, which the graph it is added to forwards.
    pub fn set_update_rate(&mut self, rate: UpdateRate) {
        self.update_rate = rate;
        (self.rate_current_time, self.rate_time_jump) = match rate {
            UpdateRate::EveryFrame => (None, None),
            UpdateRate::Fixed { .. } => (
                clock_pin("rate_current_time", ClockRole::CurrentTime),
                clock_pin("rate_time_jump", ClockRole::TimeJump),
            ),
        };
    }

    pub fn update_rate(&self) -> UpdateRate {
        self.update_rate
    }

    /// At a fixed rate, the clock its ticks are scheduled on: its current
    /// time and its jump.
    pub(crate) fn rate_clock(&self) -> Option<(&InputPin<DtyTimePoint>, &InputPin<DtyEvent>)> {
        self.rate_current_time.as_ref().zip(self.rate_time_jump.as_ref())
    }

    pub fn callee(&self) -> &Callee {
        &self.callee
    }

    pub fn arguments(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.arguments
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![self.output.clone()]
    }
}

impl DynOutputNode for DtnCall {
    fn data_type(&self) -> DataType {
        self.output.data_type.clone()
    }
}

impl TypedDataNode for DtnCall {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnCall {
    fn into_node(self) -> IrNode {
        IrNode::Call(Box::new(self))
    }
}

fn clock_pin<T: StaticPinKind>(name: &str, role: ClockRole) -> Option<InputPin<T>> {
    Some(InputPin::new(name).with_role(Role::Inherited(InheritedRole::Clock(role))))
}

fn argument_pin(slot: &InputSlot) -> InputPin<TypedAtConstruction> {
    let mut pin = InputPin::new_typed(
        slot.contract.id.as_str(),
        DataType::Slot(slot.contract.slot_type.clone()),
    );
    pin.label = slot.label.clone();
    pin.description = slot.description.clone();
    pin.role = slot.contract.role.clone();
    if let Some(editing) = &slot.editing_spec {
        pin.metadata = Some(editing.clone());
    }
    pin
}
