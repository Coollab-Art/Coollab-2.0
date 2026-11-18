//! The pins and parameters playing an inherited role, through which the
//! render size and the date reach what reads them. See
//! `249-Role Parameters.md`.

use crate::Callee;
use crate::data_graph::DataNode;
use crate::ir::{DtnParameterDyn, IrGraph};
use crate::pin::{InputPin, IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyDate, DtyImageSize};
use slots::{InheritedRole, Role};
use utils::{Result, internal_error};

/// A pin playing `role`, named and typed after it.
pub fn role_input(role: &InheritedRole) -> InputPin<TypedAtConstruction> {
    InputPin::new_typed(role.slot_id(), DataType::Slot(role.slot_type()))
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
#[derive(Debug, Clone, Copy)]
pub struct RoleProducers {
    pub render_size: Option<OutputPin<DtyImageSize>>,
    pub current_date: Option<OutputPin<DtyDate>>,
}

impl RoleProducers {
    /// What plays `role`, for `connect_role_inputs`.
    pub fn producer_of(&self, role: &InheritedRole) -> Option<OutputPin<TypedAtConstruction>> {
        match role {
            InheritedRole::RenderSize { .. } => {
                self.render_size.map(IntoOutputPin::into_output_pin)
            }
            InheritedRole::CurrentDate => self.current_date.map(IntoOutputPin::into_output_pin),
            InheritedRole::CurrentTime
            | InheritedRole::FrameDelta
            | InheritedRole::FrameIndex
            | InheritedRole::FrameRate
            | InheritedRole::TimeJump
            | InheritedRole::TickProgress => None,
        }
    }
}

/// Declares on `graph` one parameter per role of `roles`, the first at
/// `first_index`: the role parameters a scene's interface lists after its
/// positional inputs.
pub fn declare_role_parameters(
    graph: &mut IrGraph,
    roles: &[InheritedRole],
    first_index: usize,
) -> Result<RoleProducers> {
    let mut producers = RoleProducers {
        render_size: None,
        current_date: None,
    };
    for (index, role) in (first_index..).zip(roles) {
        let parameter = DtnParameterDyn::new(index, DataType::Slot(role.slot_type()))
            .with_role(Role::Inherited(role.clone()));
        let producer = graph.add_node(parameter);
        match role {
            InheritedRole::RenderSize { .. } => {
                producers.render_size = Some(producer.try_typed()?);
            }
            InheritedRole::CurrentDate => producers.current_date = Some(producer.try_typed()?),
            InheritedRole::CurrentTime
            | InheritedRole::FrameDelta
            | InheritedRole::FrameIndex
            | InheritedRole::FrameRate
            | InheritedRole::TimeJump
            | InheritedRole::TickProgress => {
                return Err(internal_error!(
                    "no role parameter of the {role} role is produced yet"
                ));
            }
        }
    }
    Ok(producers)
}
