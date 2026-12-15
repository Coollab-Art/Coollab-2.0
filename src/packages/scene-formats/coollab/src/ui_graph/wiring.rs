//! What the wires into a UiNode carry, read from the UiNodes placed before it.

use super::place::SceneLowering;
use super::{UiNodeIndex, interface_of};
use compiler::hir_graph::HirGraph;
use compiler::pin::{OutputPin, OutputPins, TypedAtConstruction, produced_slot_type};
use scene_format::{Wire, read_member};
use slots::{Interface, SlotPath, SlotType, refusal_error};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

impl SceneLowering<'_> {
    /// What each wire into the UiNode at `index` carries, by the input or member it plugs into:
    /// its producer's output - or, from a scene passed as a function of some of its inputs, that
    /// function, where the input `reader` declares takes it (`Placed::read_as_function`).
    /// `reader` is the UiNode's interface, `None` for one whose inputs read no function. A user
    /// error on a wire reading a function its scene cannot be passed as.
    pub(super) fn wires_into(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        reader: Option<&Interface>,
    ) -> Result<BTreeMap<SlotPath, Wire>> {
        self.wires_into_from(graph, index, reader, |_| true)
    }

    /// [`Self::wires_into`], of the wires from the UiNodes `keep_producer` keeps alone.
    pub(super) fn wires_into_from(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        reader: Option<&Interface>,
        keep_producer: impl Fn(UiNodeIndex) -> bool,
    ) -> Result<BTreeMap<SlotPath, Wire>> {
        let mut wired = BTreeMap::new();
        let wires = self.connections_into(index).iter();
        for connection in wires.filter(|wire| keep_producer(wire.from)) {
            let reads = reader.and_then(|reader| reader.input_contract_at(&connection.to_input));
            // A scene wired into an input calling it on each row is compiled into its reader's
            // (`BoundSlots::functions`): no data on the wire.
            if reads.is_some_and(|reads| reads.is_called_on_rows()) {
                continue;
            }
            let in_the_wire = || format!("reading the wire into '{}'", connection.to_input);
            let placed = self
                .placed(connection.from)
                .internal_context("it is fed by a node that has not been built yet")?;
            let value = output_at(graph, &placed.outputs, &connection.from_output)
                .with_context(in_the_wire)?;
            let read_as_function =
                (placed.read_as_function).get(&(index, connection.to_input.clone()));
            let producer = match (read_as_function, reads) {
                (Some(Ok(function)), Some(_)) => function.clone(),
                (Some(Err(refusal)), Some(reads)) => {
                    let from = produced_slot_type(&value).unwrap_or_else(|| reads.slot_type());
                    let input = connection.to_input.to_string();
                    return Err(refusal_error(&from, &reads.slot_type(), &input, refusal));
                }
                // Given no `reader`, the UiNode reads no function: asking its interface,
                // `SceneLowering::functions_by_wire` read none for it either.
                (Some(_), None) | (None, _) => value,
            };
            let from_interface = interface_of(&self.ui_node(connection.from)?.kind, self.scenes)?;
            wired.insert(
                connection.to_input.clone(),
                Wire::new(
                    producer,
                    (from_interface.output_contract_at(&connection.from_output)).cloned(),
                    connection.conversion.clone(),
                ),
            );
        }
        Ok(wired)
    }
}

/// The output at `path` of a UiNode whose outputs are `outputs`: one of them,
/// or a member of one, at any depth.
fn output_at(
    graph: &mut HirGraph,
    outputs: &OutputPins,
    path: &SlotPath,
) -> Result<OutputPin<TypedAtConstruction>> {
    let missing = || {
        user_error!("the node it comes from has no output '{path}'")
            .fix("its file no longer declares that output: move the wire to another output, or remove it")
    };
    let mut producer = outputs
        .iter()
        .find(|(name, _)| *name == path.slot.as_str())
        .map(|(_, producer)| producer.clone())
        .ok_or_else(missing)?;
    let has_member = producer
        .pin_type()
        .as_data_slot()
        .is_some_and(|slot_type| slot_type.member_type(&path.member).is_some());
    if !path.member.is_root() && !has_member {
        return Err(missing());
    }
    for id in path.member.ids() {
        let Some(SlotType::Bundle { bundle, .. }) = producer.pin_type().as_data_slot().cloned()
        else {
            return Err(internal_error!(
                "'{path}' is a member of the output, yet '{id}' is read from no Bundle"
            ));
        };
        producer = read_member(graph, producer, bundle, id)?;
    }
    Ok(producer)
}
