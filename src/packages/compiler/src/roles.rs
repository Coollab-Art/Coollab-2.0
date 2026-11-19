//! The pins and parameters playing an inherited role, through which the
//! render size, the date and the clock's parts reach what reads them. See
//! `249-Role Parameters.md` and `250-Clock Roles.md`.

use crate::Callee;
use crate::data_graph::DataNode;
use crate::ir::{DtnParameterDyn, IrGraph};
use crate::pin::{InputPin, IntoOutputPin, OutputPin, StaticPinKind, TypedAtConstruction};
use runtime::operations::prelude::{DataType, WithDataType};
use slots::{InheritedRole, InputSlot, Role};
use utils::{OptionExt, Result};

/// A pin playing `role`, named and typed after it.
pub fn role_input(role: &InheritedRole) -> InputPin<TypedAtConstruction> {
    InputPin::new_typed(role.slot_id().as_str(), DataType::Slot(role.slot_type()))
        .with_role(Role::Inherited(role.clone()))
}

/// One pin per inherited role `callees`' bodies read, playing it: a
/// container's own pins, which its graph forwards (`DataGraph::add_node`).
pub(crate) fn forwarded_role_inputs<'a>(
    callees: impl IntoIterator<Item = &'a Callee>,
) -> Vec<InputPin<TypedAtConstruction>> {
    let mut roles: Vec<&InheritedRole> = Vec::new();
    for role in callees.into_iter().flat_map(Callee::body_roles) {
        if !roles.contains(&role) {
            roles.push(role);
        }
    }
    roles.into_iter().map(role_input).collect()
}

/// Connects each of `node`'s unplugged pins playing an inherited role to
/// what `producer_of` gives for that role, asked only for a pin of the
/// role's type. A pin left unplugged - of another type, or given nothing -
/// is for codegen to report.
pub fn connect_role_inputs(
    node: &mut dyn DataNode,
    mut producer_of: impl FnMut(&InheritedRole) -> Option<OutputPin<TypedAtConstruction>>,
) -> Result<()> {
    for pin in node.input_pins_mut() {
        if pin.from().is_some() {
            continue;
        }
        let Some(role) = pin.role().and_then(Role::inherited).cloned() else {
            continue;
        };
        if !DataType::Slot(role.slot_type()).plugs_into(&pin.data_type()) {
            continue;
        }
        if let Some(producer) = producer_of(&role) {
            pin.connect(producer)?;
        }
    }
    Ok(())
}

/// What plays each inherited role a builder reads or wires: a unit's role
/// parameters, for a format whose code reads them by role.
#[derive(Debug, Clone, Default)]
pub struct RoleProducers(Vec<(InheritedRole, OutputPin<TypedAtConstruction>)>);

impl RoleProducers {
    pub fn new() -> Self {
        Self::default()
    }

    /// These, with `role` played by `producer`.
    pub fn with(mut self, role: InheritedRole, producer: impl IntoOutputPin) -> Self {
        self.0.push((role, producer.into_output_pin()));
        self
    }

    /// What plays `role`, for `connect_role_inputs`.
    pub fn producer_of(&self, role: &InheritedRole) -> Option<OutputPin<TypedAtConstruction>> {
        self.0
            .iter()
            .find(|(played, _)| played == role)
            .map(|(_, producer)| producer.clone())
    }

    /// What plays `role`, which the builder cannot do without.
    pub fn required<K: StaticPinKind + WithDataType>(
        &self,
        role: &InheritedRole,
    ) -> Result<OutputPin<K>> {
        self.producer_of(role)
            .with_internal_context(|| format!("nothing plays the {role} role"))?
            .try_typed()
    }
}

/// Declares on `graph` one parameter node per input of `inputs`, in order:
/// the producers of the inputs playing no inherited role, in order, and what
/// plays each inherited role. A Bundle input reads one parameter per simple
/// part (`SlotType::leaves`), as a `DtnCall` passes it, so an input's first
/// parameter follows every part of the inputs before it.
pub fn declare_parameters(
    graph: &mut IrGraph,
    inputs: &[InputSlot],
) -> (Vec<OutputPin<TypedAtConstruction>>, RoleProducers) {
    let mut positional = Vec::new();
    let mut roles = RoleProducers::new();
    let mut index = 0;
    for slot in inputs {
        let contract = &slot.contract;
        let slot_type = contract.slot_type();
        let first = index;
        index += slot_type.leaf_count();
        let mut parameter = DtnParameterDyn::new(first, DataType::Slot(slot_type));
        parameter.role = contract.role.clone();
        let producer = graph.add_node(parameter);
        match contract.role.as_ref().and_then(Role::inherited) {
            Some(role) => roles = roles.with(role.clone(), producer),
            None => positional.push(producer),
        }
    }
    (positional, roles)
}
