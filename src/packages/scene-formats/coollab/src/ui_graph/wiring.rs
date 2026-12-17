//! What feeds the inputs of a placement - a wire from a UiNode placed before it, through the
//! scenes of its bridge, or the placement nested in the input - read once, as a value, as a
//! function of some of its inputs, or called on each row.

use super::place::SceneLowering;
use super::place::placing_in;
use super::{Producer, UiConnection, UiNodeIndex, bridge_step_pins, interface_of};
use compiler::hir_graph::HirGraph;
use compiler::pin::{OutputPin, OutputPins, TypedAtConstruction, produced_slot_type};
use scene_format::{Wire, read_member};
use slots::{
    InputSlotContract, Interface, OutputSlotContract, PassableScene, SlotPath, SlotType,
    refusal_error,
};
use std::collections::BTreeMap;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

impl<'a> SceneLowering<'a> {
    /// What feeds each input of the UiNode at `index`, by the input or member it plugs into: each
    /// wire into it, and each placement nested in its own, placed here
    /// ([`Self::nested_feeds`]), read as [`Self::read_feed`] says. `reader` is the UiNode's
    /// interface, `None` for one whose inputs read no function. Also the warnings of what is
    /// nested in it, and of the scenes its wires are routed through.
    pub(super) fn feeds_into(
        &mut self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        reader: Option<&Interface>,
    ) -> Result<(BTreeMap<SlotPath, Wire>, Vec<Error>)> {
        let (mut wired, mut warnings) = self.canvas_feeds_into(graph, index, reader)?;
        let Some(placement) = self.ui_node(index)?.placement() else {
            return Ok((wired, warnings));
        };
        let (nested, nested_warnings) = self.nested_feeds(graph, placement, reader, None)?;
        wired.extend(nested);
        warnings.extend(nested_warnings);
        Ok((wired, warnings))
    }

    /// [`Self::feeds_into`], of the wires of the canvas alone, each routed through the scenes of
    /// its bridge ([`UiConnection::bridge`]), placed here.
    pub(super) fn canvas_feeds_into(
        &mut self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        reader: Option<&Interface>,
    ) -> Result<(BTreeMap<SlotPath, Wire>, Vec<Error>)> {
        let mut wired = BTreeMap::new();
        let mut warnings = Vec::new();
        for connection in self.connections_into(index).to_vec() {
            let reads = reader.and_then(|reader| reader.input_contract_at(&connection.to_input));
            // A scene wired into an input calling it on each row is compiled into its reader's
            // (`BoundSlots::functions`): no data on the wire.
            if reads.is_some_and(InputSlotContract::is_called_on_rows) {
                continue;
            }
            let source = Producer::UiNode(self.ui_node(connection.from)?.id());
            let from_interface = interface_of(&self.ui_node(connection.from)?.kind, self.scenes)?;
            let source_contract = from_interface.output_contract_at(&connection.from_output);
            let source = Feed {
                from: source,
                output: connection.from_output.clone(),
                contract: source_contract.cloned(),
            };
            let feed = self.routed_through_bridge(graph, connection, source, &mut warnings)?;
            let producer =
                self.read_feed(graph, feed.from, &feed.output, reads, &connection.to_input)?;
            wired.insert(
                connection.to_input.clone(),
                Wire::new(producer, feed.contract, connection.conversion.clone()),
            );
        }
        Ok((wired, warnings))
    }

    /// The scenes of the bridge of `connection` into the graph, in order: its source, `feed`,
    /// wired into the first's input, each one's output into the next's, their warnings onto
    /// `warnings`. Returns what then feeds its target: the last's output, or `feed` itself for a
    /// wire through no bridge.
    fn routed_through_bridge(
        &mut self,
        graph: &mut HirGraph,
        connection: &'a UiConnection,
        feed: Feed,
        warnings: &mut Vec<Error>,
    ) -> Result<Feed> {
        let Feed {
            mut from,
            mut output,
            mut contract,
        } = feed;
        for step in connection.bridge.values() {
            let scene = step.scene(self.scenes)?;
            let interface = scene.interface().ready_or_error()?;
            let (input, step_output) = bridge_step_pins(interface)
                .with_context(|| format!("routing a wire through '{}'", step.label))?;
            let into = SlotPath::of_slot(input);
            let reads = interface.input_contract_at(&into);
            let producer = self.read_feed(graph, from, &output, reads, &into)?;
            let passed = BTreeMap::from([(into, Wire::new(producer, contract, None))]);
            output = SlotPath::of_slot(step_output);
            contract = interface.output_contract_at(&output).cloned();
            let (_, warned) = self.place_off_canvas(graph, step, None, passed)?;
            warnings.extend(warned);
            from = Producer::Placement(step.id);
        }
        Ok(Feed {
            from,
            output,
            contract,
        })
    }

    /// What the output `output` of the UiNode, or the placement nested in one, `from`, placed
    /// before, feeds the input `into` of a reader declaring `reads` of it - `None` for one reading
    /// no function: its value, or, for a whole output of a scene into an input reading a
    /// function, that scene passed as a function of some of its inputs
    /// (`slots::PassableScene::read_by`), built once per arguments. A user error where it cannot
    /// be passed as the function `reads` reads.
    pub(super) fn read_feed(
        &mut self,
        graph: &mut HirGraph,
        from: Producer,
        output: &SlotPath,
        reads: Option<&InputSlotContract>,
        into: &SlotPath,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let at = placing_in(self.host, &self.enclosing, self.scene_render_size);
        let placed = (self.producers.get_mut(&from))
            .internal_context("it is fed by a node that has not been built yet")?;
        let value = match from {
            Producer::UiNode(_) => output_at(graph, &placed.outputs, output, || {
                user_error!("the node it comes from has no output '{output}'").fix(
                    "its file no longer declares that output: move the wire to another output, or remove it",
                )
            })
            .with_context(|| format!("reading the wire into '{into}'"))?,
            // Picked for the input, or held off the canvas: no wire the user could move. Its
            // output is not named, as it may be one only known while its scene declared it.
            Producer::Placement(_) => output_at(graph, &placed.outputs, output, || {
                user_error!("the scene picked for '{into}' no longer has the output it fed it from")
                    .fix("pick its scene again for this input, or pick another one")
            })?,
            Producer::Layer(layer) => {
                return Err(internal_error!(
                    "'{into}' is fed by the layer {layer}, which feeds nothing"
                ));
            }
        };
        let (Some(reads), Some(passable)) = (reads, &placed.passable) else {
            return Ok(value);
        };
        if !output.member.is_root() || reads.code_functions_read().next().is_none() {
            return Ok(value);
        }
        let passable_scene = PassableScene {
            interface: &passable.interface,
            label: (&passable.placement.label).into(),
            user_wires: &passable.user_wires,
        };
        match passable_scene.read_by(reads)? {
            Ok(None) => Ok(value),
            Ok(Some(function)) => {
                if let Some(built) = placed.functions.get(&function.arguments) {
                    return Ok(built.clone());
                }
                let built = passable.place_as_function(graph, &at, &function)?;
                placed.functions.insert(function.arguments, built.clone());
                Ok(built)
            }
            Err(refusal) => {
                let from = produced_slot_type(&value).unwrap_or_else(|| reads.slot_type());
                let into = into.to_string();
                Err(refusal_error(&from, &reads.slot_type(), &into, &refusal))
            }
        }
    }
}

/// The output at `path` of a UiNode whose outputs are `outputs`: one of them,
/// or a member of one, at any depth.
fn output_at(
    graph: &mut HirGraph,
    outputs: &OutputPins,
    path: &SlotPath,
    missing: impl Fn() -> Error,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut producer = outputs
        .iter()
        .find(|(name, _)| *name == path.slot.as_str())
        .map(|(_, producer)| producer.clone())
        .ok_or_else(&missing)?;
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

/// An output feeding a wire: the output `output`, of `contract`, of `from`, placed before.
struct Feed {
    from: Producer,
    output: SlotPath,
    contract: Option<OutputSlotContract>,
}
