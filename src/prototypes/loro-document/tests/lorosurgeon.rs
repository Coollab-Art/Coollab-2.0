//! Scenario 1, second half: the same model through `lorosurgeon`'s derives,
//! to compare with our serde translation (`src/lib.rs`).

use loro::{ExportMode, LoroDoc};
use lorosurgeon::{DocSync, Hydrate, Reconcile};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Hydrate, Reconcile)]
enum Value {
    Float(f64),
    Int(i64),
}

#[derive(Debug, Clone, PartialEq, Hydrate, Reconcile)]
struct Pos {
    x: f64,
    y: f64,
}

#[derive(Debug, Clone, PartialEq, Hydrate, Reconcile)]
struct Node {
    definition: String,
    pos: Pos,
    pin_values: HashMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Hydrate, Reconcile)]
#[loro(root = "scene")]
struct Scene {
    name: String,
    nodes: HashMap<String, Node>,
}

fn scene() -> Scene {
    Scene {
        name: "Main".into(),
        nodes: HashMap::from([(
            "a".to_owned(),
            Node {
                definition: "generator.fs".into(),
                pos: Pos { x: 0.0, y: 0.0 },
                pin_values: HashMap::from([("amount".to_owned(), Value::Float(0.5))]),
            },
        )]),
    }
}

#[test]
fn derives_round_trip_and_merge_per_field() {
    let alice = LoroDoc::new();
    scene().to_doc(&alice).unwrap();
    alice.commit();
    assert_eq!(Scene::from_doc(&alice).unwrap(), scene());

    let bob = LoroDoc::new();
    bob.import(&alice.export(ExportMode::all_updates()).unwrap())
        .unwrap();

    // Each edits the whole typed scene and writes it back: only what changed
    // becomes operations.
    let before = alice.oplog_vv();
    let mut edited = Scene::from_doc(&alice).unwrap();
    edited
        .nodes
        .get_mut("a")
        .unwrap()
        .pin_values
        .insert("speed".into(), Value::Int(2));
    edited.to_doc(&alice).unwrap();
    alice.commit();
    let record = alice.export(ExportMode::updates(&before)).unwrap().len();

    let mut edited = Scene::from_doc(&bob).unwrap();
    edited.nodes.get_mut("a").unwrap().pos = Pos { x: 9.0, y: 9.0 };
    edited.to_doc(&bob).unwrap();
    bob.commit();

    alice
        .import(&bob.export(ExportMode::updates(&alice.oplog_vv())).unwrap())
        .unwrap();
    let merged = Scene::from_doc(&alice).unwrap();
    let node = &merged.nodes["a"];
    assert_eq!(node.pin_values.len(), 2, "Alice's value kept");
    assert_eq!(node.pos, Pos { x: 9.0, y: 9.0 }, "Bob's move kept");
    println!("lorosurgeon: writing back a whole scene after one change made a {record} B record");
}
