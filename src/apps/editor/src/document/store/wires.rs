use super::{
    CONVERSION, WIRE_NODE, WIRE_OUTPUT, WIRES, child_map_or_inserted, from_loro, parse_id,
    scene_child, write_fields,
};
use crate::document::{NodeId, SceneId};
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use loro::{Container, LoroDoc, LoroMap, ValueOrContainer};
use serde::Deserialize;
use slots::Conversion;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A wire as its map holds it: where it comes from, and the conversion the
/// user chose on it, each part under its own key - absent at its default.
/// Ids are written as decimal strings: an id is a 64-bit hash, which a Loro
/// integer (signed) can't hold.
#[derive(Deserialize)]
pub(super) struct WireFields {
    node: NodeId,
    output: String,
    conversion: Conversion,
    /// The steps of its bridge, by id (`BRIDGE`). Not written before format 15, nor for a wire
    /// plugging without one.
    #[serde(default)]
    pub bridge: BTreeMap<String, serde_json::Value>,
}

/// A map of its source, and one of its conversion made with it, so two
/// peers' first choices on it can't overwrite each other.
pub(in crate::document) fn add_wire(
    doc: &LoroDoc,
    scene: SceneId,
    wire: Wire<NodeId>,
) -> Result<()> {
    let map = scene_child(doc, scene, WIRES)?
        .insert_container(&wire_key(wire.to), LoroMap::new())
        .internal_context("could not write a wire in the document")?;
    write_wire_source(&map, wire.from)?;
    map.insert_container(CONVERSION, LoroMap::new())
        .internal_context("could not write a wire in the document")?;
    Ok(())
}

/// The wire into `wire.to` comes from `wire.from` from now on: its source
/// changes in place, so a peer's change to its conversion meanwhile holds.
pub(in crate::document) fn rewire(doc: &LoroDoc, scene: SceneId, wire: Wire<NodeId>) -> Result<()> {
    write_wire_source(&wire_map(doc, scene, wire.to)?, wire.from)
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
    let map = child_map_or_inserted(&wire_map(doc, scene, to)?, CONVERSION)?;
    // A part at its default is left out of the serialized form.
    let written = write_fields(&map, &conversion.cloned().unwrap_or_default())?;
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

/// The map of the wire into `to`.
pub(super) fn wire_map(doc: &LoroDoc, scene: SceneId, to: InPin<NodeId>) -> Result<LoroMap> {
    let key = wire_key(to);
    match scene_child(doc, scene, WIRES)?.get(&key) {
        Some(ValueOrContainer::Container(Container::Map(map))) => Ok(map),
        Some(_) => Err(internal_error!("wire {key} in the document is not a map")),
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

/// The wire into `to` of the authored scene `scene`, and the conversion chosen
/// on it; `None` once it is not there.
pub(in crate::document) fn wire_read(
    doc: &LoroDoc,
    scene: SceneId,
    to: InPin<NodeId>,
) -> Result<Option<(Wire<NodeId>, Option<Conversion>)>> {
    let key = wire_key(to);
    let fields = match scene_child(doc, scene, WIRES)?.get(&key) {
        Some(ValueOrContainer::Container(Container::Map(map))) => from_loro(map.get_deep_value())?,
        Some(_) => return Err(internal_error!("wire {key} in the document is not a map")),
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
            node: fields.node,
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
    use super::super::{AuthoredSceneSpec, insert_scene, scenes};
    use super::*;
    use crate::document::EntrySource;
    use scene_format::EntryMetadata;

    /// Each part is written on its own: one no longer chosen goes, the
    /// others stay.
    #[test]
    fn a_part_back_at_its_default_leaves_the_wire() {
        let doc = LoroDoc::new();
        let scene = SceneId::from_raw(1);
        insert_scene(
            &doc,
            scene,
            "Scene 1",
            &EntryMetadata::default(),
            0.0,
            AuthoredSceneSpec::Graph,
        )
        .unwrap();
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
                EntrySource::Graph(graph) => graph.conversions.get(&wire.to).cloned(),
                EntrySource::Particles { .. }
                | EntrySource::Switcher(_)
                | EntrySource::Copy(_)
                | EntrySource::AuthoredTable(_) => {
                    panic!("a graph")
                }
            };
        let rounded_and_wrapped = Conversion {
            read_in: Some(slots::ReadIn::Rounded(slots::Rounding::Ceil)),
            fit: Some(slots::Fit::Wrap),
            ..Conversion::default()
        };
        set_wire_conversion(&doc, scene, wire.to, Some(&rounded_and_wrapped)).unwrap();
        let wrapped = Conversion {
            read_in: None,
            ..rounded_and_wrapped
        };
        set_wire_conversion(&doc, scene, wire.to, Some(&wrapped)).unwrap();
        assert_eq!(conversion_of(&doc), Some(wrapped));
        set_wire_conversion(&doc, scene, wire.to, None).unwrap();
        assert_eq!(conversion_of(&doc), None);
    }
}
