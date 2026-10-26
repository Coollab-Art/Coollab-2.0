//! The scenarios of phase 0b, one test each. Each prints what it measured:
//! `cargo test -p loro-document -- --nocapture --test-threads=2`.

use loro::{ExportMode, Frontiers, LoroDoc, UndoManager, VersionVector};
use loro_document::{Children, Document, Node, Project, Source, Value, simulate_day};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

fn scene_with_node(children: Children) -> Project {
    let project = Project::new(children);
    project.add_scene("main", "Main");
    project.add_node("main", "a", "generator.fs", [0.0, 0.0]);
    project.doc.commit();
    project
}

/// 1. Our typed translation round-trips the whole document.
#[test]
fn typed_translation_round_trips() {
    let project = scene_with_node(Children::Eager);
    project.add_node("main", "b", "post.fs", [10.0, 20.0]);
    project.set_pin_value("main", "b", "amount", Some(&Value::Float(0.5)));
    project.set_pin_value("main", "b", "offset", Some(&Value::Vec2([1.0, 2.0])));
    project.add_wire(
        "main",
        "b",
        "inputImage",
        &Source {
            node: "a".into(),
            output: "image".into(),
        },
    );
    project.doc.commit();

    let expected = Document {
        scenes: BTreeMap::from([(
            "main".to_owned(),
            loro_document::Scene {
                name: "Main".into(),
                nodes: BTreeMap::from([
                    (
                        "a".to_owned(),
                        Node {
                            definition: "generator.fs".into(),
                            pos: [0.0, 0.0],
                            pin_values: BTreeMap::new(),
                        },
                    ),
                    (
                        "b".to_owned(),
                        Node {
                            definition: "post.fs".into(),
                            pos: [10.0, 20.0],
                            pin_values: BTreeMap::from([
                                ("amount".to_owned(), Value::Float(0.5)),
                                ("offset".to_owned(), Value::Vec2([1.0, 2.0])),
                            ]),
                        },
                    ),
                ]),
                wires: BTreeMap::from([(
                    "b/inputImage".to_owned(),
                    Source {
                        node: "a".into(),
                        output: "image".into(),
                    },
                )]),
            },
        )]),
    };
    assert_eq!(project.read(), expected);
    // A peer reads the same.
    assert_eq!(project.peer().read(), expected);
}

/// 2. Two peers giving the same node its first pin value at once.
#[test]
fn child_containers_and_concurrent_first_values() {
    for children in [Children::Lazy, Children::Eager, Children::Mergeable] {
        let alice = scene_with_node(children);
        let bob = alice.peer();
        alice.set_pin_value("main", "a", "amount", Some(&Value::Float(0.25)));
        alice.doc.commit();
        bob.set_pin_value("main", "a", "speed", Some(&Value::Float(2.0)));
        bob.doc.commit();
        alice.sync_from(&bob);
        bob.sync_from(&alice);

        let node = alice.read_node("main", "a").unwrap();
        assert_eq!(alice.read(), bob.read(), "{children:?}: converged");
        println!(
            "{children:?}: pin values after merging both first values: {:?}",
            node.pin_values.keys().collect::<Vec<_>>()
        );
        let both_kept = node.pin_values.len() == 2;
        match children {
            Children::Lazy => assert!(!both_kept, "lazy creation loses one side"),
            Children::Eager | Children::Mergeable => assert!(both_kept),
        }
    }
}

/// 3. Undo and redo on one peer give back exactly what was there.
#[test]
fn solo_undo_is_exact() {
    for children in [Children::Eager, Children::Mergeable] {
        let project = scene_with_node(children);
        let mut undo = UndoManager::new(&project.doc);
        let initial = project.read();

        let steps: Vec<Box<dyn Fn(&Project)>> = vec![
            Box::new(|p| p.add_node("main", "b", "post.fs", [5.0, 5.0])),
            Box::new(|p| p.set_pin_value("main", "b", "amount", Some(&Value::Float(0.5)))),
            Box::new(|p| {
                p.add_wire(
                    "main",
                    "b",
                    "inputImage",
                    &Source {
                        node: "a".into(),
                        output: "image".into(),
                    },
                )
            }),
            Box::new(|p| p.move_node("main", "a", [100.0, 0.0])),
            // Deleting a node that has values and wires.
            Box::new(|p| p.remove_node("main", "b")),
        ];
        let mut states = vec![initial.clone()];
        for step in &steps {
            step(&project);
            project.doc.commit();
            states.push(project.read());
        }
        let mut mismatches = 0;
        for expected in states.iter().rev().skip(1) {
            assert!(undo.undo().unwrap());
            mismatches += usize::from(&project.read() != expected);
        }
        for expected in states.iter().skip(1) {
            assert!(undo.redo().unwrap());
            mismatches += usize::from(&project.read() != expected);
        }
        println!(
            "{children:?}: {} steps undone then redone, {mismatches} states differing from the original",
            steps.len()
        );
        if children == Children::Eager {
            assert_eq!(mismatches, 0);
        }
    }
}

/// 4. Undo with a peer's changes interleaved.
#[test]
fn undo_after_a_merge() {
    for children in [Children::Eager, Children::Mergeable] {
        let alice = scene_with_node(children);
        alice.set_pin_value("main", "a", "amount", Some(&Value::Float(0.5)));
        alice.doc.commit();
        let bob = alice.peer();
        let mut undo = UndoManager::new(&alice.doc);

        // Alice deletes the node while Bob, not yet synced, changes a value on it.
        alice.remove_node("main", "a");
        alice.doc.commit();
        bob.set_pin_value("main", "a", "speed", Some(&Value::Float(3.0)));
        bob.doc.commit();
        alice.sync_from(&bob);
        bob.sync_from(&alice);
        assert!(alice.read_node("main", "a").is_none(), "the deletion wins");

        // Alice undoes her deletion.
        assert!(undo.undo().unwrap());
        bob.sync_from(&alice);
        let restored = alice.read_node("main", "a");
        println!(
            "{children:?}: node restored after undoing a deletion Bob edited concurrently: {restored:?}"
        );
        assert_eq!(alice.read(), bob.read(), "{children:?}: converged");

        // Alice moves the node, Bob moves it after, Alice undoes her move: Bob's stays.
        alice.move_node("main", "a", [1.0, 1.0]);
        alice.doc.commit();
        bob.sync_from(&alice);
        bob.move_node("main", "a", [2.0, 2.0]);
        bob.doc.commit();
        alice.sync_from(&bob);
        undo.undo().unwrap();
        bob.sync_from(&alice);
        println!(
            "{children:?}: position after Alice undoes her move, Bob having moved it since: {:?}",
            alice.read_node("main", "a").map(|node| node.pos)
        );
    }
}

/// 5. A slider drag: 50 values on one pin, grouped, is one undo step.
#[test]
fn grouping_makes_one_undo_step() {
    let project = scene_with_node(Children::Eager);
    let mut undo = UndoManager::new(&project.doc);
    undo.group_start().unwrap();
    for index in 0..50 {
        project.set_pin_value("main", "a", "amount", Some(&Value::Float(index as f64)));
        project.doc.commit();
    }
    undo.group_end();
    assert!(undo.undo().unwrap());
    assert!(
        project
            .read_node("main", "a")
            .unwrap()
            .pin_values
            .is_empty(),
        "one undo took the whole group back"
    );
    assert!(!undo.can_undo());

    // A remote change arriving in the middle of a group.
    let bob = project.peer();
    let mut undo = UndoManager::new(&project.doc);
    undo.group_start().unwrap();
    for index in 0..10 {
        if index == 5 {
            bob.set_pin_value("main", "a", "amount", Some(&Value::Float(-1.0)));
            bob.doc.commit();
            project.sync_from(&bob);
        }
        project.set_pin_value("main", "a", "speed", Some(&Value::Float(index as f64)));
        project.doc.commit();
    }
    undo.group_end();
    let mut steps = 0;
    while undo.undo().unwrap() {
        steps += 1;
    }
    println!("a group with a remote change in its middle undoes in {steps} step(s)");
}

fn kib(bytes: usize) -> String {
    format!("{:.1} KiB", bytes as f64 / 1024.0)
}

/// 6. What a day of editing weighs.
#[test]
fn size_after_a_day() {
    let project = Project::new(Children::Eager);
    let mut previous = VersionVector::default();
    let mut records = Vec::new();
    simulate_day(&project, 2000, 30, |project| {
        records.push(
            project
                .doc
                .export(ExportMode::updates(&previous))
                .unwrap()
                .len(),
        );
        previous = project.doc.oplog_vv();
    });
    records.sort_unstable();
    let total: usize = records.iter().sum();
    let snapshot = project.doc.export(ExportMode::Snapshot).unwrap().len();
    let shallow = project
        .doc
        .export(ExportMode::shallow_snapshot(&project.doc.oplog_frontiers()))
        .unwrap()
        .len();
    let state = serde_json::to_vec(&project.read()).unwrap().len();
    println!("{} records (one per command)", records.len());
    println!(
        "  per record: median {} B, p90 {} B, max {} B",
        records[records.len() / 2],
        records[records.len() * 9 / 10],
        records[records.len() - 1]
    );
    println!("  all records: {}", kib(total));
    println!("  full snapshot (all history): {}", kib(snapshot));
    println!("  shallow snapshot (no history): {}", kib(shallow));
    println!("  the state alone as JSON: {}", kib(state));
}

fn best_of(runs: usize, mut task: impl FnMut()) -> Duration {
    (0..runs)
        .map(|_| {
            let started = Instant::now();
            task();
            started.elapsed()
        })
        .min()
        .unwrap()
}

/// 7. Opening the project: every record one by one, or one snapshot.
#[test]
fn load_time() {
    let project = Project::new(Children::Eager);
    let mut previous = VersionVector::default();
    let mut records = Vec::new();
    simulate_day(&project, 2000, 30, |project| {
        records.push(project.doc.export(ExportMode::updates(&previous)).unwrap());
        previous = project.doc.oplog_vv();
    });
    let snapshot = project.doc.export(ExportMode::Snapshot).unwrap();
    let all_updates = project.doc.export(ExportMode::all_updates()).unwrap();

    let one_by_one = best_of(5, || {
        let doc = LoroDoc::new();
        for record in &records {
            doc.import(record).unwrap();
        }
    });
    let batched = best_of(5, || {
        let doc = LoroDoc::new();
        doc.import_batch(&records).unwrap();
    });
    let merged = best_of(5, || {
        LoroDoc::new().import(&all_updates).unwrap();
    });
    let from_snapshot = best_of(5, || {
        LoroDoc::from_snapshot(&snapshot).unwrap();
    });
    println!("loading 2000 commands (debug build):");
    println!(
        "  {} records imported one by one: {one_by_one:?}",
        records.len()
    );
    println!("  the same records as one batch: {batched:?}");
    println!("  one consolidated update: {merged:?}");
    println!("  the full snapshot: {from_snapshot:?}");
}

/// 8. A format change: the state migrated as JSON into a fresh document.
#[test]
fn migrating_a_snapshot() {
    // Version 1 stored positions as `{"x", "y"}`.
    let old = Project::new(Children::Eager);
    old.add_scene("main", "Main");
    old.add_node("main", "a", "generator.fs", [0.0, 0.0]);
    old.set_pin_value("main", "a", "amount", Some(&Value::Float(0.5)));
    old.doc.commit();
    let nodes = old.doc.get_map("scenes");
    let loro::ValueOrContainer::Container(loro::Container::Map(scene)) = nodes.get("main").unwrap()
    else {
        panic!()
    };
    let loro::ValueOrContainer::Container(loro::Container::Map(nodes)) =
        scene.get("nodes").unwrap()
    else {
        panic!()
    };
    let loro::ValueOrContainer::Container(loro::Container::Map(node)) = nodes.get("a").unwrap()
    else {
        panic!()
    };
    node.insert(
        "pos",
        loro_document::to_loro(&serde_json::json!({ "x": 3.0, "y": 4.0 })),
    )
    .unwrap();
    old.doc.commit();
    let snapshot = old.doc.export(ExportMode::Snapshot).unwrap();

    // The migration: the snapshot's state as JSON, transformed.
    let loaded = LoroDoc::from_snapshot(&snapshot).unwrap();
    let mut json = serde_json::to_value(loaded.get_deep_value()).unwrap();
    for scene in json["scenes"].as_object_mut().unwrap().values_mut() {
        for node in scene["nodes"].as_object_mut().unwrap().values_mut() {
            let pos = node["pos"].take();
            node["pos"] = serde_json::json!([pos["x"], pos["y"]]);
        }
    }
    let migrated: Document = serde_json::from_value(json).unwrap();

    // A new epoch: a fresh document written from the migrated state.
    let fresh = Project::new(Children::Eager);
    for (scene_id, scene) in &migrated.scenes {
        fresh.add_scene(scene_id, &scene.name);
        for (node_id, node) in &scene.nodes {
            fresh.add_node(scene_id, node_id, &node.definition, node.pos);
            for (pin, value) in &node.pin_values {
                fresh.set_pin_value(scene_id, node_id, pin, Some(value));
            }
        }
        for (key, source) in &scene.wires {
            let (to, input) = key.split_once('/').unwrap();
            fresh.add_wire(scene_id, to, input, source);
        }
    }
    fresh.doc.commit();
    assert_eq!(fresh.read(), migrated);
    assert_eq!(fresh.read_node("main", "a").unwrap().pos, [3.0, 4.0]);
    println!(
        "migrated: history goes from {} changes to {} (a new epoch)",
        loaded.len_changes(),
        fresh.doc.len_changes()
    );
}

/// The map entries a diff touched, as (container, key).
fn touched(doc: &LoroDoc, from: &Frontiers, to: &Frontiers) -> BTreeMap<(String, String), String> {
    let mut keys = BTreeMap::new();
    for (container, diff) in doc.diff(from, to).unwrap().iter() {
        if let loro::event::Diff::Map(map) = diff {
            for (key, value) in &map.updated {
                let value = value
                    .as_ref()
                    .map(|value| format!("{:?}", value.get_deep_value()))
                    .unwrap_or_else(|| "deleted".to_owned());
                keys.insert((container.to_string(), key.to_string()), value);
            }
        }
    }
    keys
}

/// "You both changed this": the entries both sides changed since they
/// diverged, with each side's value.
fn concurrent_overwrites(
    doc: &LoroDoc,
    common: &Frontiers,
    mine: &Frontiers,
    theirs: &Frontiers,
) -> Vec<((String, String), String, String)> {
    let my_changes = touched(doc, common, mine);
    let their_changes = touched(doc, common, theirs);
    my_changes
        .into_iter()
        .filter_map(|(key, my_value)| {
            let their_value = their_changes.get(&key)?;
            (their_value != &my_value).then(|| (key, my_value, their_value.clone()))
        })
        .collect()
}

/// 9. Finding what both peers changed, for the merge review.
#[test]
fn detecting_concurrent_overwrites() {
    let alice = scene_with_node(Children::Eager);
    alice.add_node("main", "b", "post.fs", [0.0, 0.0]);
    alice.doc.commit();
    let bob = alice.peer();
    let common = alice.doc.oplog_frontiers();

    alice.set_pin_value("main", "a", "amount", Some(&Value::Float(0.1)));
    alice.move_node("main", "b", [5.0, 5.0]);
    alice.doc.commit();
    bob.set_pin_value("main", "a", "amount", Some(&Value::Float(0.9)));
    bob.set_pin_value("main", "a", "speed", Some(&Value::Float(2.0)));
    bob.doc.commit();
    let mine = alice.doc.oplog_frontiers();
    let theirs = bob.doc.oplog_frontiers();
    alice.sync_from(&bob);

    let conflicts = concurrent_overwrites(&alice.doc, &common, &mine, &theirs);
    println!("conflicts found: {conflicts:#?}");
    let keys: BTreeSet<&str> = conflicts
        .iter()
        .map(|((_, key), ..)| key.as_str())
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["amount"]),
        "only the pin both changed"
    );
    let winner = alice.read_node("main", "a").unwrap().pin_values["amount"].clone();
    println!("the value kept: {winner:?} (decided by peer ids, which nobody chooses)");
}

/// Undo, then put back every field the undo reverted that a peer had changed
/// since: what I undo is mine only, and their newer values stay. On top of
/// Loro's undo, so its own transformations (text, lists) still apply.
fn undo_keeping_others_changes(project: &Project, undo: &mut UndoManager) -> bool {
    let before = project.doc.oplog_frontiers();
    if !undo.undo().unwrap() {
        return false;
    }
    let after = project.doc.oplog_frontiers();
    let me = project.doc.peer_id();
    let then = project.doc.fork_at(&before).unwrap();
    let mut restored = false;
    for (container, diff) in project.doc.diff(&before, &after).unwrap().iter() {
        let loro::event::Diff::Map(map) = diff else {
            continue;
        };
        let current = project.doc.get_map(container.clone());
        let previous = then.get_map(container.clone());
        for key in map.updated.keys() {
            let last_editor = previous.get_last_editor(key);
            if last_editor.is_none() || last_editor == Some(me) {
                continue;
            }
            match previous.get(key) {
                Some(loro::ValueOrContainer::Value(value)) => current.insert(key, value).unwrap(),
                None => current.delete(key).unwrap(),
                // A child container: Loro's undo already handles its identity.
                Some(loro::ValueOrContainer::Container(_)) => continue,
            }
            restored = true;
        }
    }
    if restored {
        project.doc.set_next_commit_origin("undo-keeps-others");
        project.doc.commit();
    }
    true
}

/// The rule above: undoing my move of two nodes after Bob moved one of them
/// reverts only the node he didn't touch since.
#[test]
fn undo_leaves_a_peers_newer_change_alone() {
    let alice = scene_with_node(Children::Eager);
    alice.add_node("main", "b", "post.fs", [0.0, 0.0]);
    alice.doc.commit();
    let bob = alice.peer();
    let mut undo = UndoManager::new(&alice.doc);
    undo.add_exclude_origin_prefix("undo-keeps-others");

    // One command moving both nodes.
    alice.move_node("main", "a", [1.0, 1.0]);
    alice.move_node("main", "b", [1.0, 1.0]);
    alice.doc.commit();
    bob.sync_from(&alice);
    bob.move_node("main", "b", [2.0, 2.0]);
    bob.doc.commit();
    alice.sync_from(&bob);

    assert!(undo_keeping_others_changes(&alice, &mut undo));
    bob.sync_from(&alice);
    assert_eq!(
        alice.read_node("main", "a").unwrap().pos,
        [0.0, 0.0],
        "mine undone"
    );
    assert_eq!(
        alice.read_node("main", "b").unwrap().pos,
        [2.0, 2.0],
        "Bob's kept"
    );
    assert_eq!(alice.read(), bob.read());

    // Redo puts back only what the undo actually reverted.
    assert!(undo.redo().unwrap());
    println!(
        "after redo: a at {:?}, b at {:?}",
        alice.read_node("main", "a").unwrap().pos,
        alice.read_node("main", "b").unwrap().pos
    );
}
