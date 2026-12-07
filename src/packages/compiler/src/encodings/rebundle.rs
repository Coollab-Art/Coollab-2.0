use super::conversions::leaf_conversion;
use super::produced::{ProducedEncodings, produced_encoding_read_as};
use crate::ir::{HirBundle, HirBundleMember, IrGraph, output_spec};
use crate::pin::{InputPinGroup, InputPinView, OutputPin, OutputPinAddress, TypedAtConstruction};
use slots::{LeafAcceptance, MatchedLeafPath, MemberPath, SlotType, StorageRequirement};
use utils::{OptionExt, Result, internal_error};

/// Rewires each Bundle input a part of which needs a conversion to a Bundle
/// rebuilt from its producer's members, whose leaf member pins each accept
/// what their part does: its conversions are then inserted before those
/// pins, as before any leaf input. What it adds lowers to no operation.
pub(super) fn rebundle_per_member(graph: &mut IrGraph) -> Result<()> {
    // Rebuilding a Bundle from its producer's members changes no encoding.
    let mut known = ProducedEncodings::default();
    for consumer in 0..graph.nodes.len() {
        let mut splits = Vec::new();
        {
            let node = graph
                .nodes
                .get(consumer)
                .internal_context("an IrNode index out of the graph")?;
            for (pin_index, pin) in node.input_pins().iter().enumerate() {
                let pin_type = pin.pin_type();
                let (Some(wanted @ SlotType::Bundle { .. }), Some(from)) =
                    (pin_type.as_data_slot(), pin.from())
                else {
                    continue;
                };
                if pin.accepts().is_empty() {
                    continue;
                }
                let matched = matched_paths(graph, from, wanted)?;
                if a_leaf_needs_a_conversion(graph, &mut known, *pin, from, &matched)? {
                    splits.push((
                        pin_index,
                        from,
                        wanted.clone(),
                        pin.accepts().to_vec(),
                        matched,
                    ));
                }
            }
        }
        for (pin_index, from, wanted, accepts, matched) in splits {
            let producer = OutputPin::new_typed(from, output_spec(&graph.nodes, from)?.pin_type);
            let rebuilt = rebuilt_bundle(
                graph,
                producer,
                &wanted,
                &accepts,
                &matched,
                &MemberPath::root(),
            )?;
            let node = graph
                .nodes
                .get_mut(consumer)
                .internal_context("an IrNode index out of the graph")?;
            let mut pins = node.input_pins_mut();
            let pin = pins
                .get_mut(pin_index)
                .internal_context("an input pin out of its IrNode")?;
            pin.connect_dyn(rebuilt)?;
        }
    }
    Ok(())
}

/// The leaves of `wanted`, what a pin reading `from` asks, matched in what
/// `from` produces.
fn matched_paths(
    graph: &IrGraph,
    from: OutputPinAddress,
    wanted: &SlotType,
) -> Result<Vec<MatchedLeafPath>> {
    let produced = output_spec(&graph.nodes, from)?.pin_type;
    produced
        .as_data_slot()
        .and_then(|produced| produced.matched_leaf_paths(wanted))
        .with_internal_context(|| format!("a {produced:?} plugged into a {wanted:?}"))
}

/// Whether a leaf of the Bundle `pin` reads from `from`, `matched`, needs a
/// conversion, as it would once rebuilt into a leaf pin of its own.
fn a_leaf_needs_a_conversion(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    pin: &dyn InputPinView,
    from: OutputPinAddress,
    matched: &[MatchedLeafPath],
) -> Result<bool> {
    let produced_type = output_spec(&graph.nodes, from)?.pin_type;
    for leaf in matched {
        let Some((_, accepts, storage)) = pin.accepts().iter().find(|(at, ..)| *at == leaf.wanted)
        else {
            continue;
        };
        let conversion = leaf_conversion(
            &leaf.matched.wanted,
            accepts,
            StorageRequirement::formats_of(storage.as_ref()),
            pin.name(),
            Some(*leaf.matched.produced.value_type()),
            || produced_encoding_read_as(graph, known, from, &produced_type, &leaf.produced),
        )?;
        if conversion.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `wanted`, a Bundle, rebuilt from the members of `producer` standing for
/// its own (`HirBundleMember`) as `matched` found them, a leaf one
/// accepting what `accepts` lists at its path under `path`. A part of an
/// optional Bundle is optional.
fn rebuilt_bundle(
    graph: &mut IrGraph,
    producer: OutputPin<TypedAtConstruction>,
    wanted: &SlotType,
    accepts: &[LeafAcceptance],
    matched: &[MatchedLeafPath],
    path: &MemberPath,
) -> Result<OutputPin<TypedAtConstruction>> {
    let produced_type = producer.pin_type();
    let (
        SlotType::Bundle {
            bundle: wanted_bundle,
            optional,
        },
        Some(SlotType::Bundle {
            bundle: produced,
            optional: produced_optional,
        }),
    ) = (wanted, produced_type.as_data_slot())
    else {
        return Err(internal_error!(
            "a {produced_type:?} plugged into a {wanted:?}"
        ));
    };
    let mut rebuilt = HirBundle::with_optional(wanted_bundle.clone(), *optional);
    let depth = path.ids().len();
    for (pin, wanted_member) in rebuilt.members.iter_mut().zip(wanted_bundle.members()) {
        let member_path = path.then(&wanted_member.id);
        // The member of `producer` every leaf under the wanted one is in.
        let found = matched
            .iter()
            .find(|leaf| leaf.wanted.starts_with(&member_path))
            .and_then(|leaf| leaf.produced.ids().get(depth))
            .with_internal_context(|| {
                format!(
                    "a {produced_type:?} plugged into a {wanted:?}, which it has no `{}` of",
                    wanted_member.id
                )
            })?;
        let mut member =
            HirBundleMember::with_optional(produced.clone(), found, *produced_optional)?;
        member.bundle.connect(producer.clone())?;
        let member = graph.add_node(member);
        match &wanted_member.slot_type {
            SlotType::Bundle { .. } => {
                let wanted_member_type = wanted_member.slot_type.clone().optional_if(*optional);
                let rebuilt_member = rebuilt_bundle(
                    graph,
                    member,
                    &wanted_member_type,
                    accepts,
                    matched,
                    &member_path,
                )?;
                pin.connect(rebuilt_member)?;
            }
            SlotType::Leaf(_) | SlotType::Function(_) => {
                pin.connect(member)?;
                pin.accepts = accepts
                    .iter()
                    .filter(|(at, ..)| *at == member_path)
                    .map(|(_, accepted, storage)| {
                        (MemberPath::root(), accepted.clone(), storage.clone())
                    })
                    .collect();
            }
        }
    }
    Ok(graph.add_node(rebuilt))
}
