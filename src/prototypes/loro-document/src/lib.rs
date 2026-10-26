//! Phase 0b of the serialization plan (the vault's `Serialization.md`): the
//! editor's document on Loro, to measure what `207-Project Document and
//! Sync.md` rests on before building on it. Throwaway - the tests in `tests/`
//! are the measurements, and the crate goes once their results are recorded.
//!
//! The model mirrors the editor's shape with stand-ins, since the editor is an
//! app nothing can depend on: a project holds scenes, a scene holds nodes keyed
//! by id and wires keyed by the input they plug into.

use loro::{Container, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Value {
    Float(f64),
    Int(i64),
    Vec2([f64; 2]),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Node {
    pub definition: String,
    pub pos: [f64; 2],
    pub pin_values: BTreeMap<String, Value>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Source {
    pub node: String,
    pub output: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Scene {
    pub name: String,
    pub nodes: BTreeMap<String, Node>,
    /// Keyed by `"<node>/<input>"`: an input holds one wire.
    pub wires: BTreeMap<String, Source>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Document {
    pub scenes: BTreeMap<String, Scene>,
}

/// How a node's child containers come to exist - what scenario 2 compares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Children {
    /// Created with the node, in `add_node`.
    Eager,
    /// Created by the first edit that needs it (`get_or_create_container`).
    Lazy,
    /// Created by the first edit that needs it, as a mergeable container:
    /// the same identity whoever creates it.
    Mergeable,
}

/// A typed value as a Loro value, through JSON: `LoroValue`'s human-readable
/// serde form is plain JSON.
pub fn to_loro<T: Serialize>(value: &T) -> LoroValue {
    serde_json::from_value(serde_json::to_value(value).unwrap()).unwrap()
}

pub fn from_loro<T: DeserializeOwned>(value: LoroValue) -> T {
    serde_json::from_value(serde_json::to_value(value).unwrap()).unwrap()
}

/// The editor's document on one `LoroDoc`, and the edits that write it.
pub struct Project {
    pub doc: LoroDoc,
    pub children: Children,
}

impl Project {
    pub fn new(children: Children) -> Self {
        Self {
            doc: LoroDoc::new(),
            children,
        }
    }

    /// Another peer of the same project: a fresh session reading what this one
    /// wrote so far.
    pub fn peer(&self) -> Self {
        let peer = Self::new(self.children);
        peer.doc
            .import(&self.doc.export(loro::ExportMode::all_updates()).unwrap())
            .unwrap();
        peer
    }

    pub fn sync_from(&self, other: &Project) {
        self.doc
            .import(
                &other
                    .doc
                    .export(loro::ExportMode::updates(&self.doc.oplog_vv()))
                    .unwrap(),
            )
            .unwrap();
    }

    fn scenes(&self) -> LoroMap {
        self.doc.get_map("scenes")
    }

    pub fn add_scene(&self, id: &str, name: &str) {
        let scene = self.scenes().insert_container(id, LoroMap::new()).unwrap();
        scene.insert("name", name).unwrap();
        scene.insert_container("nodes", LoroMap::new()).unwrap();
        scene.insert_container("wires", LoroMap::new()).unwrap();
    }

    fn scene(&self, scene: &str) -> LoroMap {
        child_map(&self.scenes(), scene).expect("no such scene")
    }

    fn nodes(&self, scene: &str) -> LoroMap {
        child_map(&self.scene(scene), "nodes").unwrap()
    }

    fn node(&self, scene: &str, node: &str) -> Option<LoroMap> {
        child_map(&self.nodes(scene), node)
    }

    pub fn add_node(&self, scene: &str, id: &str, definition: &str, pos: [f64; 2]) {
        let node = self
            .nodes(scene)
            .insert_container(id, LoroMap::new())
            .unwrap();
        node.insert("definition", definition).unwrap();
        node.insert("pos", to_loro(&pos)).unwrap();
        if self.children == Children::Eager {
            node.insert_container("pin_values", LoroMap::new()).unwrap();
        }
    }

    pub fn remove_node(&self, scene: &str, id: &str) {
        self.nodes(scene).delete(id).unwrap();
        let wires = child_map(&self.scene(scene), "wires").unwrap();
        let stale: Vec<String> = wires
            .keys()
            .map(|key| key.to_string())
            .filter(|key| key.starts_with(&format!("{id}/")))
            .collect();
        for key in stale {
            wires.delete(&key).unwrap();
        }
    }

    pub fn move_node(&self, scene: &str, id: &str, pos: [f64; 2]) {
        if let Some(node) = self.node(scene, id) {
            node.insert("pos", to_loro(&pos)).unwrap();
        }
    }

    pub fn set_pin_value(&self, scene: &str, id: &str, pin: &str, value: Option<&Value>) {
        let Some(node) = self.node(scene, id) else {
            return;
        };
        let pin_values = match self.children {
            Children::Eager => child_map(&node, "pin_values").unwrap(),
            // Deprecated for the very loss scenario 2 demonstrates.
            #[allow(deprecated)]
            Children::Lazy => node
                .get_or_create_container("pin_values", LoroMap::new())
                .unwrap(),
            Children::Mergeable => node.ensure_mergeable_map("pin_values").unwrap(),
        };
        match value {
            Some(value) => pin_values.insert(pin, to_loro(value)).unwrap(),
            None => pin_values.delete(pin).unwrap(),
        }
    }

    pub fn add_wire(&self, scene: &str, to: &str, input: &str, from: &Source) {
        child_map(&self.scene(scene), "wires")
            .unwrap()
            .insert(&format!("{to}/{input}"), to_loro(from))
            .unwrap();
    }

    /// The whole document, typed.
    pub fn read(&self) -> Document {
        let mut value = self.doc.get_deep_value();
        // A node created lazily has no `pin_values` until its first value.
        fill_missing_pin_values(&mut value);
        from_loro(value)
    }

    pub fn read_node(&self, scene: &str, id: &str) -> Option<Node> {
        let mut value = self.node(scene, id)?.get_deep_value();
        if let LoroValue::Map(map) = &mut value {
            let map = map.make_mut();
            map.entry("pin_values".into())
                .or_insert_with(|| LoroValue::Map(Default::default()));
        }
        Some(from_loro(value))
    }
}

fn child_map(map: &LoroMap, key: &str) -> Option<LoroMap> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::Map(child)) => Some(child),
        _ => None,
    }
}

fn fill_missing_pin_values(value: &mut LoroValue) {
    let LoroValue::Map(root) = value else { return };
    let Some(LoroValue::Map(scenes)) = root.make_mut().get_mut("scenes") else {
        return;
    };
    for scene in scenes.make_mut().values_mut() {
        let LoroValue::Map(scene) = scene else {
            continue;
        };
        let Some(LoroValue::Map(nodes)) = scene.make_mut().get_mut("nodes") else {
            continue;
        };
        for node in nodes.make_mut().values_mut() {
            if let LoroValue::Map(node) = node {
                node.make_mut()
                    .entry("pin_values".into())
                    .or_insert_with(|| LoroValue::Map(Default::default()));
            }
        }
    }
}

/// A typical day of editing, deterministic: `count` commands over `node_count`
/// nodes, each its own commit, as one command is one record.
pub fn simulate_day(
    project: &Project,
    count: usize,
    node_count: usize,
    mut after_commit: impl FnMut(&Project),
) {
    project.add_scene("main", "Main");
    project.doc.commit();
    after_commit(project);
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move |bound: usize| {
        // xorshift: deterministic and dependency-free.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    for index in 0..node_count {
        project.add_node(
            "main",
            &format!("n{index}"),
            "generator.fs",
            [index as f64 * 50.0, 0.0],
        );
        project.doc.commit();
        after_commit(project);
    }
    for step in 0..count {
        let node = format!("n{}", next(node_count));
        match next(10) {
            // Mostly values and moves, as a session of tweaking is.
            0..=4 => project.set_pin_value(
                "main",
                &node,
                ["amount", "speed", "size"][next(3)],
                Some(&Value::Float(next(1000) as f64 / 1000.0)),
            ),
            5..=7 => project.move_node("main", &node, [next(2000) as f64, next(2000) as f64]),
            8 => project.add_wire(
                "main",
                &node,
                "inputImage",
                &Source {
                    node: format!("n{}", next(node_count)),
                    output: "image".into(),
                },
            ),
            _ => {
                // Replace the node: remove it and place a new one under the same id.
                project.remove_node("main", &node);
                project.add_node("main", &node, "post.fs", [step as f64, 0.0]);
            }
        }
        project.doc.commit();
        after_commit(project);
    }
}
