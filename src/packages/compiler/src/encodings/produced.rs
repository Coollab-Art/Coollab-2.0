use crate::data_graph::DataNode;
use crate::ir::{IrGraph, IrNode, output_spec};
use crate::pin::{NodeIndex, OutputPinAddress};
use runtime::operations::prelude::DataType;
use slots::prelude::{ImageEncodingValue, Value};
use slots::{Encoding, MemberPath, ProducerInputs, SlotId, resolve_produced};
use std::collections::HashMap;
use utils::{OptionExt, Result, internal_error};

/// What [`produced_encoding`] found of each part of each output, while the
/// wiring it followed stays as it was: a pass rewiring an input starts a new
/// one. Each wire is followed once, however many inputs read through it.
#[derive(Default)]
pub(crate) struct ProducedEncodings(HashMap<(OutputPinAddress, MemberPath), Option<Encoding>>);

/// The encoding what `from` produces is in, when the compiler knows it;
/// `None` when only the data says, at runtime.
pub(crate) fn produced_encoding(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
) -> Result<Option<Encoding>> {
    produced_encoding_at(graph, known, from, &MemberPath::root())
}

/// `produced_encoding` of the leaf at `path` of what `from` produces, a
/// Bundle's members followed to what fills them, each found in its producer
/// as codegen finds it (`SlotType::matched_leaves`).
fn produced_encoding_at(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
    path: &MemberPath,
) -> Result<Option<Encoding>> {
    let key = (from, path.clone());
    if let Some(found) = known.0.get(&key) {
        return Ok(*found);
    }
    let found = followed_encoding_at(graph, known, from, path)?;
    known.0.insert(key, found);
    Ok(found)
}

/// [`produced_encoding_at`], followed along the wires.
fn followed_encoding_at(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
    path: &MemberPath,
) -> Result<Option<Encoding>> {
    let NodeIndex(index) = from.node;
    let node = graph
        .nodes
        .get(index)
        .internal_context("a pin wired to an IrNode out of the graph")?;
    match node {
        IrNode::BundleMember(member) => {
            let Some(bundle) = member.bundle.from else {
                return Ok(None);
            };
            let in_bundle = MemberPath::root().then(&member.member().id).joined(path);
            produced_encoding_read_as(graph, known, bundle, &member.bundle.data_type(), &in_bundle)
        }
        IrNode::Bundle(bundle) => {
            let filled_by = path.split_first().and_then(|(first, rest)| {
                let pin = bundle
                    .members
                    .iter()
                    .find(|pin| pin.name == first.as_str())?;
                Some((pin.from?, pin.data_type(), rest))
            });
            let Some((from, wanted, rest)) = filled_by else {
                return Ok(None);
            };
            produced_encoding_read_as(graph, known, from, &wanted, &rest)
        }
        // Every other IrNode declares what it produces on its output
        // (`OutputPinSpec::produces`), followed along the wires into it; a
        // part declared nowhere is known from its data alone (a file
        // decoded).
        node => {
            let spec = output_spec(&graph.nodes, from)?;
            let Some(produces) = spec
                .produces
                .iter()
                .find_map(|(at, produces)| (at == path).then_some(produces))
            else {
                return Ok(None);
            };
            let kind = spec
                .data_type
                .as_slot()
                .and_then(|slot_type| slot_type.member_type(path))
                .and_then(|member| member.as_simple().map(|simple| *simple.kind()));
            resolve_produced(
                produces,
                kind.as_ref(),
                path,
                &mut WiredInputs { graph, known, node },
            )
        }
    }
}

/// The input pins of `node`, an IrNode of `graph`, as what is wired into
/// them makes them: what [`resolve_produced`] reads of the producer it
/// resolves.
struct WiredInputs<'a> {
    graph: &'a IrGraph,
    known: &'a mut ProducedEncodings,
    node: &'a IrNode,
}

impl WiredInputs<'_> {
    /// Its pin `input`'s producer; `None` when unplugged, which codegen
    /// refuses.
    fn producer(&self, input: &SlotId) -> Result<Option<(OutputPinAddress, DataType)>> {
        let pins = self.node.input_pins();
        let pin = pins
            .iter()
            .find(|pin| pin.name() == input.as_str())
            .with_internal_context(|| {
                format!("an output produced as its input `{input}`, which it has no pin for")
            })?;
        Ok(pin.from().map(|from| (from, pin.data_type())))
    }
}

impl ProducerInputs for WiredInputs<'_> {
    fn received(&mut self, input: &SlotId, path: &MemberPath) -> Result<Option<Encoding>> {
        match self.producer(input)? {
            Some((from, wanted)) => {
                produced_encoding_read_as(self.graph, self.known, from, &wanted, path)
            }
            None => Ok(None),
        }
    }

    /// Known when a constant feeds it.
    fn held(&mut self, input: &SlotId) -> Result<Option<Encoding>> {
        let Some((from, _)) = self.producer(input)? else {
            return Ok(None);
        };
        let NodeIndex(index) = from.node;
        Ok(match self.graph.nodes.get(index) {
            Some(IrNode::Constant(constant)) => match &constant.value {
                Value::ImageEncoding(ImageEncodingValue(encoding)) => Some(*encoding),
                value => {
                    return Err(internal_error!(
                        "an encoding is read from a constant {value:?}"
                    ));
                }
            },
            Some(_) => None,
            None => return Err(internal_error!("a pin wired to an IrNode out of the graph")),
        })
    }
}

/// `produced_encoding_at` of the leaf at `path` of `wanted`, what a pin
/// reading `from` asks: the leaf of what `from` produces standing for it.
pub(super) fn produced_encoding_read_as(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
    wanted: &DataType,
    path: &MemberPath,
) -> Result<Option<Encoding>> {
    match path_in_producer(graph, from, wanted, path)? {
        Some(produced_path) => produced_encoding_at(graph, known, from, &produced_path),
        None => Ok(None),
    }
}

/// `path`, a leaf of `wanted`, as the path of the leaf of what `from`
/// produces standing for it; `None` when none does.
fn path_in_producer(
    graph: &IrGraph,
    from: OutputPinAddress,
    wanted: &DataType,
    path: &MemberPath,
) -> Result<Option<MemberPath>> {
    let produced = output_spec(&graph.nodes, from)?.data_type;
    let (Some(produced), Some(wanted)) = (produced.as_slot(), wanted.as_slot()) else {
        return Ok(path.is_root().then(MemberPath::root));
    };
    Ok(produced
        .matched_leaf_paths(wanted)
        .and_then(|matched| matched.into_iter().find(|leaf| &leaf.wanted == path))
        .map(|leaf| leaf.produced))
}
