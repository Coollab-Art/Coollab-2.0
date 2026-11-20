use super::{
    CONVERSION, WIRE_NODE, WIRE_OUTPUT, WIRES, child_map_or_inserted, from_loro, parse_id,
    scene_child, write_fields,
};
use crate::document::{NodeId, SceneId};
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use loro::{Container, LoroDoc, LoroMap, ValueOrContainer};
use serde::Deserialize;
use slots::Conversion;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A wire as its map holds it: where it comes from, and the conversion the
/// user chose on it, each part under its own key - absent at its default.
/// Ids are written as decimal strings: an id is a 64-bit hash, which a Loro
/// integer (signed) can't hold. A wire written before conversions existed is
/// a plain value of its source alone, which reads the same.
#[derive(Deserialize)]
pub(super) struct WireFields {
    node: String,
    output: String,
    #[serde(default)]
    conversion: Conversion,
}

/// A map of its source, and one of its conversion made with it, so two
/// peers' first choices on it can't overwrite each other.
pub(in crate::document) fn add_wire(
    doc: &LoroDoc,
    scene: SceneId,
    wire: Wire<NodeId>,
) -> Result<()> {
    insert_wire_map(
        &scene_child(doc, scene, WIRES)?,
        &wire_key(wire.to),
        wire.from,
    )?;
    Ok(())
}

/// The wire under `key` in `wires` made a map of its source `from`, and an
/// empty one of its conversion.
fn insert_wire_map(wires: &LoroMap, key: &str, from: OutPin<NodeId>) -> Result<LoroMap> {
    let map = wires
        .insert_container(key, LoroMap::new())
        .internal_context("could not write a wire in the document")?;
    write_wire_source(&map, from)?;
    map.insert_container(CONVERSION, LoroMap::new())
        .internal_context("could not write a wire in the document")?;
    Ok(map)
}

/// The wire into `wire.to` comes from `wire.from` from now on: its source
/// changes in place, so a peer's change to its conversion meanwhile holds.
pub(in crate::document) fn rewire(doc: &LoroDoc, scene: SceneId, wire: Wire<NodeId>) -> Result<()> {
    write_wire_source(&wire_map_upgrading(doc, scene, wire.to)?, wire.from)
}

/// The conversion chosen on the wire into `to`, each part under its own key
/// so two peers changing two of them both keep theirs; `None` puts every
/// part back to its default.
pub(in crate::document) fn set_wire_conversion(
    doc: &LoroDoc,
    scene: SceneId,
    to: InPin<NodeId>,
    conversion: Option<&Conversion>,
) -> Result<()> {
    let map = child_map_or_inserted(&wire_map_upgrading(doc, scene, to)?, CONVERSION)?;
    // A part at its default is left out of the serialized form.
    let written = write_fields(&map, &conversion.copied().unwrap_or_default())?;
    // Only what is there: a delete is an op too, which would win over a
    // peer's concurrent choice of the part.
    let gone: Vec<String> = map
        .keys()
        .map(|part| part.to_string())
        .filter(|part| !written.contains(part))
        .collect();
    for part in gone {
        map.delete(&part)
            .internal_context("could not write a wire's conversion")?;
    }
    Ok(())
}

/// The map of the wire into `to`; one stored in the plain form from before
/// conversions existed is made a map first (`265-Wires in the Editor.md`).
// Two peers making the same old wire a map at once keep one of the two
// maps: a change made in the other is lost, which only an old project can
// meet, once per wire.
fn wire_map_upgrading(doc: &LoroDoc, scene: SceneId, to: InPin<NodeId>) -> Result<LoroMap> {
    let wires = scene_child(doc, scene, WIRES)?;
    let key = wire_key(to);
    match wires.get(&key) {
        Some(ValueOrContainer::Container(Container::Map(map))) => Ok(map),
        Some(ValueOrContainer::Value(value)) => {
            let wire = parse_wire(&key, from_loro(value)?)?.0;
            insert_wire_map(&wires, &key, wire.from)
        }
        Some(ValueOrContainer::Container(_)) => {
            Err(internal_error!("wire {key} in the document is not a map"))
        }
        None => Err(internal_error!("no wire goes into {key} in scene {scene}")),
    }
}

fn write_wire_source(map: &LoroMap, from: OutPin<NodeId>) -> Result<()> {
    map.insert(WIRE_NODE, from.node.to_string())
        .and_then(|()| map.insert(WIRE_OUTPUT, from.output.0.to_string()))
        .internal_context("could not write where a wire comes from")
}

pub(in crate::document) fn remove_wire(
    doc: &LoroDoc,
    scene: SceneId,
    wire: Wire<NodeId>,
) -> Result<()> {
    scene_child(doc, scene, WIRES)?
        .delete(&wire_key(wire.to))
        .internal_context("could not remove a wire from the document")
}

/// The wire into `to` of the graph scene `scene`, and the conversion chosen
/// on it; `None` once it is not there.
pub(in crate::document) fn wire_read(
    doc: &LoroDoc,
    scene: SceneId,
    to: InPin<NodeId>,
) -> Result<Option<(Wire<NodeId>, Option<Conversion>)>> {
    let key = wire_key(to);
    let fields = match scene_child(doc, scene, WIRES)?.get(&key) {
        Some(ValueOrContainer::Value(value)) => from_loro(value)?,
        Some(ValueOrContainer::Container(Container::Map(map))) => from_loro(map.get_deep_value())?,
        Some(ValueOrContainer::Container(_)) => {
            return Err(internal_error!("wire {key} in the document is not a map"));
        }
        None => return Ok(None),
    };
    Ok(Some(parse_wire(&key, fields)?))
}

/// The input a wire key names: what replaces or removes the wire into it.
pub(in crate::document) fn wire_key_input(key: &str) -> Result<InPin<NodeId>> {
    let (to_node, input) = key
        .split_once('/')
        .internal_context("a wire in the document is not keyed by its input")?;
    Ok(InPin {
        node: to_node.parse()?,
        input: InputId(parse_id(input)?),
    })
}

/// The wire `fields` holds, and its conversion unless every part is at its
/// default.
pub(super) fn parse_wire(
    key: &str,
    fields: WireFields,
) -> Result<(Wire<NodeId>, Option<Conversion>)> {
    let wire = Wire {
        from: OutPin {
            node: fields.node.parse()?,
            output: OutputId(parse_id(&fields.output)?),
        },
        to: wire_key_input(key)?,
    };
    let conversion = (fields.conversion != Conversion::default()).then_some(fields.conversion);
    Ok((wire, conversion))
}

fn wire_key(to: InPin<NodeId>) -> String {
    format!("{}/{}", to.node, to.input.0)
}

#[cfg(test)]
mod tests {
    use super::super::{insert_scene, scenes, to_loro};
    use super::*;
    use crate::document::SceneSource;
    use std::collections::BTreeSet;

    /// A wire written before conversions existed - a plain value of its
    /// source - reads with none, and becomes a map once one is chosen.
    #[test]
    fn a_wire_in_the_old_plain_form_reads_with_no_conversion() {
        let doc = LoroDoc::new();
        let scene = SceneId::from_raw(1);
        insert_scene(&doc, scene, "Scene 1", 0.0).unwrap();
        let to = InPin {
            node: "1:2".parse::<NodeId>().unwrap(),
            input: InputId(7),
        };
        let from = OutPin {
            node: "1:1".parse::<NodeId>().unwrap(),
            output: OutputId(3),
        };
        let plain = serde_json::json!({ "node": from.node.to_string(), "output": "3" });
        scene_child(&doc, scene, WIRES)
            .unwrap()
            .insert(&wire_key(to), to_loro(&plain).unwrap())
            .unwrap();

        let read = |doc: &LoroDoc| match scenes(doc).unwrap().remove(&scene).unwrap().source {
            SceneSource::Graph(graph) => (graph.wires, graph.conversions),
            SceneSource::Format(_) | SceneSource::AuthoredTable(_) => panic!("a graph"),
        };
        let (wires, conversions) = read(&doc);
        assert_eq!(wires, BTreeSet::from([Wire { from, to }]));
        assert!(conversions.is_empty());

        let chosen = Conversion {
            kind: Some(slots::WireReading::NumberToInteger(slots::Rounding::Ceil)),
            ..Conversion::default()
        };
        set_wire_conversion(&doc, scene, to, Some(&chosen)).unwrap();
        let (wires, conversions) = read(&doc);
        assert_eq!(wires, BTreeSet::from([Wire { from, to }]));
        assert_eq!(conversions.get(&to), Some(&chosen));
    }

    /// Each part is written on its own: one no longer chosen goes, the
    /// others stay.
    #[test]
    fn a_part_back_at_its_default_leaves_the_wire() {
        let doc = LoroDoc::new();
        let scene = SceneId::from_raw(1);
        insert_scene(&doc, scene, "Scene 1", 0.0).unwrap();
        let wire = Wire {
            from: OutPin {
                node: "1:1".parse::<NodeId>().unwrap(),
                output: OutputId(0),
            },
            to: InPin {
                node: "1:2".parse::<NodeId>().unwrap(),
                input: InputId(0),
            },
        };
        add_wire(&doc, scene, wire).unwrap();
        let conversion_of =
            |doc: &LoroDoc| match scenes(doc).unwrap().remove(&scene).unwrap().source {
                SceneSource::Graph(graph) => graph.conversions.get(&wire.to).copied(),
                SceneSource::Format(_) | SceneSource::AuthoredTable(_) => panic!("a graph"),
            };
        let rounded_and_wrapped = Conversion {
            kind: Some(slots::WireReading::NumberToInteger(slots::Rounding::Ceil)),
            domain: Some(slots::DomainFit::Wrap),
            ..Conversion::default()
        };
        set_wire_conversion(&doc, scene, wire.to, Some(&rounded_and_wrapped)).unwrap();
        let wrapped = Conversion {
            kind: None,
            ..rounded_and_wrapped
        };
        set_wire_conversion(&doc, scene, wire.to, Some(&wrapped)).unwrap();
        assert_eq!(conversion_of(&doc), Some(wrapped));
        set_wire_conversion(&doc, scene, wire.to, None).unwrap();
        assert_eq!(conversion_of(&doc), None);
    }
}
