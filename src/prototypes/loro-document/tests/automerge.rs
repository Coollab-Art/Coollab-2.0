//! Scenario 11: a brief look at Automerge on the same model and the same day
//! of edits as `loro.rs`.

use automerge::AutoCommit;
use autosurgeon::{Hydrate, Reconcile, hydrate, reconcile};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Hydrate, Reconcile)]
enum Value {
    Float(f64),
}

#[derive(Debug, Clone, PartialEq, Hydrate, Reconcile)]
struct Node {
    definition: String,
    x: f64,
    y: f64,
    pin_values: HashMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Default, Hydrate, Reconcile)]
struct Scene {
    nodes: HashMap<String, Node>,
}

#[test]
fn round_trip_and_size_after_a_day() {
    let mut doc = AutoCommit::new();
    let mut scene = Scene::default();
    for index in 0..30 {
        scene.nodes.insert(
            format!("n{index}"),
            Node {
                definition: "generator.fs".into(),
                x: index as f64 * 50.0,
                y: 0.0,
                pin_values: HashMap::new(),
            },
        );
    }
    reconcile(&mut doc, &scene).unwrap();
    doc.commit();
    let read: Scene = hydrate(&doc).unwrap();
    assert_eq!(read, scene);

    // The same mix as `loro_document::simulate_day`, minus wires.
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    let mut records = 0;
    for step in 0..2000 {
        let id = format!("n{}", next(30));
        match next(10) {
            0..=4 => {
                scene.nodes.get_mut(&id).unwrap().pin_values.insert(
                    ["amount", "speed", "size"][next(3)].into(),
                    Value::Float(next(1000) as f64 / 1000.0),
                );
            }
            5..=8 => {
                let node = scene.nodes.get_mut(&id).unwrap();
                node.x = next(2000) as f64;
                node.y = next(2000) as f64;
            }
            _ => {
                scene.nodes.insert(
                    id,
                    Node {
                        definition: "post.fs".into(),
                        x: step as f64,
                        y: 0.0,
                        pin_values: HashMap::new(),
                    },
                );
            }
        }
        reconcile(&mut doc, &scene).unwrap();
        records += doc.save_incremental().len();
    }
    let saved = doc.save().len();
    println!("automerge: {records} B of incremental records, {saved} B saved compacted");
    // No undo manager: `automerge` has none (automerge#985), so per-peer undo
    // across merges would be ours to write.
}
