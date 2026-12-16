//! The editor's tests: the whole editor driven headless through
//! `test_harness` - commands, clicks and keys in, the document, the history
//! and the AccessKit tree out. Each file is one area of the editor; the
//! helpers below are what they share.

mod audio;
mod audio_file;
mod audio_levels;
mod automation;
mod bridges;
mod canvas;
mod clipboard;
mod color_ramp;
mod commands;
mod compatibility;
mod controllers;
mod debug_options;
mod errors;
mod export_dialog;
mod feedback;
mod fit;
mod graph_scenes;
mod grouped_nodes;
mod history;
mod import;
mod inspector;
mod keymap;
mod library_copies;
mod math_expression;
mod nodes_menu;
mod palette;
mod particle_conflicts;
mod particles;
mod picked_scenes;
mod placeable;
mod preview;
mod profiler;
mod project;
mod quality;
mod quit;
mod role_inputs;
mod rule_reflection;
mod runtime;
mod scene_derivation;
mod scenes;
mod settings;
mod slot_values;
mod split_pins;
mod switcher;
mod switcher_grid;
mod switcher_keys;
mod sync;
mod tables;
mod templates;
mod ui_costs;
mod wires;

use crate::command::commands::Placing;
use crate::command::commands::graph::{AddNode, Connect};
use crate::document::test_support::{
    entry_id, image_output, input, isf_entry, isf_entry_with_vertex_shader, location, rule_entry,
};
use crate::document::{NodeId, SceneId};
use crate::placeable::{PlaceAt, WireToFit};
use crate::test_harness::TestEditor;
use coollab_formats::{built_in_scenes, shipped_modules};
use coollab_scenes::CopySource;
use coollab_scenes::LibraryFileChange;
use coollab_scenes::{EntryLocation, LibraryChange, LibraryEntry};
use egui::{Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::Queryable;
use egui_noodle::{Wire, testing};
use scene_format::{EntryDeclaration, EntryMetadata};
use scene_format::{FileFormat, FileOnDisk};
use slots::LibraryEntryId;
use slots::Package;
use std::collections::{BTreeSet, HashSet};
use utils::Error;

/// Places a UiNode of the test library, top-left corner at `pos` in graph
/// space, and previews it: the tests' scenes have no Output UiNode.
fn place(editor: &mut TestEditor, name: &str, pos: Pos2) -> NodeId {
    let scene = editor.shown_scene();
    let node = editor.node(AddNode {
        placing: entry_id(name).into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: pos,
        },
        input: None,
    });
    render_node(editor, node);
    node
}

/// Where the library lists the built-in scene `id`.
fn built_in(id: &str) -> LibraryEntryId {
    let scene = (built_in_scenes().iter())
        .find(|scene| scene.id == id)
        .unwrap();
    scene.entry_id().unwrap()
}

/// Renders `node` rather than its scene's output.
fn render_node(editor: &mut TestEditor, node: NodeId) {
    editor.render_in_tests(Some(node));
    editor.settle();
}

/// Renders the shown scene's output again, after [`render_node`].
fn render_output(editor: &mut TestEditor) {
    editor.render_in_tests(None);
    editor.settle();
}

/// `from`'s image output into `to`'s input named `input_name`.
fn connect(editor: &mut TestEditor, from: NodeId, to: NodeId, input_name: &str) {
    editor
        .run_command(Connect {
            from: image_output(from),
            to: input(to, input_name),
            quick_fix: None,
        })
        .unwrap();
}

/// A generator feeding a post-process, side by side.
fn generator_into_post(editor: &mut TestEditor) -> (NodeId, NodeId) {
    let generator = place(editor, "generator.fs", Pos2::new(-300.0, -50.0));
    let post = place(editor, "post.fs", Pos2::new(0.0, -50.0));
    connect(editor, generator, post, "input_image");
    (generator, post)
}

fn undo(editor: &mut TestEditor) {
    editor
        .run_command(crate::command::commands::history::Undo)
        .unwrap();
}

fn redo(editor: &mut TestEditor) {
    editor
        .run_command(crate::command::commands::history::Redo)
        .unwrap();
}

/// `text` with `from` replaced by `to`, `from` found exactly once: a fixture or a library file
/// edited since fails the test patching it, rather than leaving it unpatched.
#[track_caller]
fn replaced(text: &str, from: &str, to: &str) -> String {
    let count = text.matches(from).count();
    assert_eq!(count, 1, "'{from}' is in the text {count} times, not once");
    text.replacen(from, to, 1)
}

/// `entry` read anew, with its warnings, as the watcher hands an edit of its file on: the project's
/// copies of its version just before take it at once (hot reload).
fn reload_entry(editor: &mut TestEditor, (entry, warnings): (LibraryEntry, Vec<Error>)) {
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        }],
        None,
    );
}

/// The ISF `content` loaded as the library file `name`, hot reloaded ([`reload_entry`]).
fn reload_library_file(editor: &mut TestEditor, name: &str, content: &str) {
    reload_entry(editor, isf_entry(name, content));
}

/// [`reload_library_file`], with the vertex shader `vertex` beside it.
fn reload_library_file_with_vertex_shader(
    editor: &mut TestEditor,
    name: &str,
    content: &str,
    vertex: &str,
) {
    reload_entry(editor, isf_entry_with_vertex_shader(name, content, vertex));
}

/// The library file `name` edited to hold the rule `text`, hot reloaded ([`reload_entry`]).
fn reload_rule_file(editor: &mut TestEditor, name: &str, text: &str) {
    reload_entry(editor, rule_entry(name, text));
}

/// `content` loaded as the library file `name` by the library's first scan finishing after the
/// project opened - the entry new to the library, so no copy was current with it: the project's
/// copies are offered it.
fn load_library_file_after_opening(editor: &mut TestEditor, name: &str, content: &str) {
    forget_library_files(editor, [location(name)]);
    reload_library_file(editor, name, content);
}

/// Upserts `entries` into the editor's library, as its watcher does: hot reloaded.
fn reload_entries(editor: &mut TestEditor, entries: Vec<LibraryEntry>) {
    let changes = (entries.into_iter())
        .map(|entry| LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings: Vec::new(),
        })
        .collect();
    editor.apply_library_reload(changes, None);
}

/// Upserts `entries` into the editor's library, as its first scan does when it finishes after
/// the project opened - each new to the library: offered.
fn load_entries_after_opening(editor: &mut TestEditor, entries: Vec<LibraryEntry>) {
    forget_library_files(editor, entries.iter().map(|entry| entry.location().clone()));
    reload_entries(editor, entries);
}

/// The shipped entries `keep` keeps, of every format, read into the editor's library with every
/// module we ship: their names and their ids.
fn load_shipped_entries(
    editor: &mut TestEditor,
    keep: impl Fn(&LibraryEntry) -> bool,
) -> Vec<(String, LibraryEntryId)> {
    let root = crate::scene_library::shipped_library_folder().unwrap();
    let extensions = CopySource::<FileOnDisk>::extensions();
    let mut ids = Vec::new();
    let mut changes = Vec::new();
    for file in walkdir::WalkDir::new(&root) {
        let file = file.unwrap();
        let read = (file.path().extension()).and_then(|extension| extension.to_str());
        if !read.is_some_and(|extension| extensions.contains(&extension)) {
            continue;
        }
        let location = EntryLocation::from_path(file.path(), Package::Coollab, &root).unwrap();
        let (entry, warnings) = LibraryEntry::read(&root, &location, &shipped_modules()).unwrap();
        if !location.is_module() {
            if !keep(&entry) {
                continue;
            }
            ids.push((entry.display_name().to_owned(), entry.id().clone()));
        }
        changes.push(LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        });
    }
    // The shipped entries replace the test library's stand-ins of their ids (its Disk, its
    // Square): two entries sharing an id, neither would be listed.
    let stand_ins: Vec<LibraryFileChange> = {
        let shipped_ids: HashSet<&LibraryEntryId> = (changes.iter())
            .filter_map(|change| match change {
                LibraryFileChange::Upsert { entry, .. } => Some(entry.id()),
                _ => None,
            })
            .collect();
        (editor.scene_library().listed_entries())
            .filter(|entry| shipped_ids.contains(entry.id()))
            .map(|entry| LibraryFileChange::Remove(entry.location().clone()))
            .collect()
    };
    changes.splice(0..0, stand_ins);
    editor.apply_library_reload(changes, None);
    ids
}

/// Removes the library files at `locations` from the library, unbeknownst to the project, as
/// its first scan finds them absent until it reads them: the batch reading them then makes them
/// new to the library, and no copy was current with them.
fn forget_library_files(
    editor: &mut TestEditor,
    locations: impl IntoIterator<Item = EntryLocation>,
) {
    let changes = locations.into_iter().map(LibraryChange::Remove);
    editor.scene_library_mut().apply(changes);
}

fn rendered_ui_node(editor: &TestEditor) -> Option<NodeId> {
    editor.node_graph().rendered_ui_node(editor.document())
}

/// The UiNodes the canvas shows of the shown scene: not those a bridge owns.
fn nodes(editor: &TestEditor) -> BTreeSet<NodeId> {
    (editor.shown_graph().nodes())
        .filter(|(_, node)| node.payload.node.owner().is_none())
        .map(|(id, _)| id)
        .collect()
}

/// Every UiNode of the shown scene and every placement nested in their inputs: what an undo must
/// restore whole.
fn all_nodes(editor: &TestEditor) -> BTreeSet<NodeId> {
    (editor.shown_graph().nodes())
        .flat_map(|(id, node)| {
            let nested = node.payload.node.nested_placements();
            std::iter::once(id).chain(nested.map(|placement| NodeId::placing(placement.id)))
        })
        .collect()
}

fn selection(editor: &TestEditor) -> BTreeSet<NodeId> {
    editor.node_graph().canvas.selection().nodes.clone()
}

/// The wires the canvas shows of every scene: not those of a UiNode a bridge owns.
fn wires(editor: &TestEditor) -> BTreeSet<Wire<NodeId>> {
    editor
        .document()
        .authored_scenes()
        .flat_map(|(_, _, scene)| {
            let graph = scene.graph();
            let is_shown = move |node: NodeId| {
                (graph.node(node)).is_some_and(|ui_node| ui_node.payload.node.owner().is_none())
            };
            (graph.wires().iter().copied())
                .filter(move |wire| is_shown(wire.from.node) && is_shown(wire.to.node))
        })
        .collect()
}

/// Every wire of every scene, those of a UiNode another owns included: what an undo must restore
/// whole.
fn all_wires(editor: &TestEditor) -> BTreeSet<Wire<NodeId>> {
    (editor.document().authored_scenes())
        .flat_map(|(_, _, scene)| scene.graph().wires().to_vec())
        .collect()
}

fn node_pos(editor: &TestEditor, node: NodeId) -> Pos2 {
    editor.document().node(node).unwrap().pos
}

/// Graph space to where it is on screen, as the canvas last drew it.
fn on_screen(editor: &TestEditor, graph_pos: Pos2) -> Pos2 {
    editor.node_graph().canvas.layout().to_global * graph_pos
}

/// A point on a wire, on screen, away from its `+` button.
fn wire_on_screen(editor: &TestEditor, wire: Wire<NodeId>) -> Pos2 {
    let layout = editor.node_graph().canvas.layout();
    let point = layout
        .wire(wire)
        .and_then(|drawn| drawn.point_off_insert_button())
        .expect("the wire was drawn");
    on_screen(editor, point)
}

/// A primary-button drag, holding `modifiers` throughout.
fn drag(editor: &mut TestEditor, from: Pos2, to: Pos2, modifiers: Modifiers) {
    send(
        editor,
        testing::drag(from, to, PointerButton::Primary, modifiers),
    );
}

fn click_at(editor: &mut TestEditor, pos: Pos2, button: PointerButton) {
    send(editor, testing::click(pos, button, Modifiers::NONE));
}

fn double_click_at(editor: &mut TestEditor, pos: Pos2) {
    send(editor, testing::double_click(pos));
}

fn send(editor: &mut TestEditor, events: Vec<egui::Event>) {
    for event in events {
        editor.ui().event(event);
    }
    editor.settle();
}

/// Clicks the one widget labelled `label`, scrolled into view first: a long
/// menu may hold it below its fold.
fn click_label(editor: &mut TestEditor, label: &str) {
    editor.ui().get_by_label(label).scroll_to_me();
    editor.settle();
    editor.ui().get_by_label(label).click();
    editor.settle();
}

/// Whether a widget labelled `label` is shown, once or more: an entry is
/// listed in each box it belongs to.
fn is_shown(editor: &TestEditor, label: &str) -> bool {
    editor.ui().query_all_by_label(label).next().is_some()
}

/// Adds the UiNode intrinsic to a scene of the id `id` (`value.number`) to
/// `scene`.
fn add_intrinsic(editor: &mut TestEditor, scene: SceneId, id: &str, pos: Pos2) -> NodeId {
    editor.node(AddNode {
        placing: Placing::Intrinsic(id.to_owned()),
        place_at: PlaceAt::Free {
            scene,
            top_left: pos,
        },
        input: None,
    })
}

fn open_nodes_menu(editor: &mut TestEditor, wire: Option<WireToFit>) {
    editor
        .run_command(crate::command::commands::nodes_menu::Open { wire, at: None })
        .unwrap();
    editor.settle();
}

/// Gives the library entry `name` the sidecar declaring `metadata`, as the watcher does after a
/// sidecar edit.
fn set_sidecar(editor: &mut TestEditor, name: &str, metadata: EntryMetadata) {
    set_sidecar_declaring(
        editor,
        name,
        EntryDeclaration {
            metadata,
            ..EntryDeclaration::default()
        },
    );
}

/// Gives the library entry `name` the sidecar `declaration`, as the watcher does after a sidecar
/// edit.
fn set_sidecar_declaring(editor: &mut TestEditor, name: &str, declaration: EntryDeclaration) {
    editor.apply_library_reload(
        vec![LibraryFileChange::Sidecar {
            location: location(name),
            sidecar: Ok(Some(declaration)),
        }],
        None,
    );
}
