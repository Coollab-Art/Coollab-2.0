//! Shader fixtures and shortcuts shared by the document, node-graph and
//! command tests.

use super::*;
use compiler_frontend::scene_library::{Library, LibraryEntry, LibraryEntryId, SceneLibrary};
use egui::Pos2;

/// Declares an audio input *before* the image one, so a translation that
/// used positions in `meta.INPUTS` would wire the image to the wrong pin:
/// the compiler declares no pin for an audio input.
pub const POST_PROCESS_WITH_AUDIO: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
{ "NAME": "sound", "TYPE": "audio" },
{ "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

/// Declares a float *before* its image input, so wiring a dropped image
/// wire to the first pin would land on the float.
pub const POST_PROCESS_WITH_FLOAT: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
{ "NAME": "amount", "TYPE": "float" },
{ "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

/// The same post-process after an edit: the image input moved first and a
/// new input appeared - the positions of every pin changed.
pub const POST_PROCESS_REORDERED: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
{ "NAME": "inputImage", "TYPE": "image" },
{ "NAME": "strength", "TYPE": "float" },
{ "NAME": "amount", "TYPE": "float" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

pub const GENERATOR: &str = r#"/*
{
  "DESCRIPTION": "generator",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

/// The three pin names that make a node a switcher transition.
pub const TRANSITION: &str = r#"/*
{
  "DESCRIPTION": "crossfade",
  "CATEGORIES": [],
  "INPUTS": [
{ "NAME": "startImage", "TYPE": "image" },
{ "NAME": "endImage", "TYPE": "image" },
{ "NAME": "progress", "TYPE": "float", "DEFAULT": 0.0, "MIN": 0.0, "MAX": 1.0 }
  ]
}
*/
void main() { gl_FragColor = mix(IMG_THIS_PIXEL(startImage), IMG_THIS_PIXEL(endImage), progress); }
"#;

/// Valid ISF metadata around GLSL that does not compile: the user's
/// mistake, not a bug of ours.
pub const BROKEN: &str = r#"/*
{
  "DESCRIPTION": "broken",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = not_declared_anywhere; }
"#;

pub fn def_id(name: &str) -> LibraryEntryId {
    LibraryEntryId {
        library: Library::Shipped,
        tab: "2D".into(),
        category: "Test".into(),
        name: name.into(),
    }
}

pub fn library() -> SceneLibrary {
    let mut library = SceneLibrary::new("nodes");
    library
        .add_or_replace_node(&def_id("generator.fs"), GENERATOR.into())
        .unwrap();
    library
        .add_or_replace_node(&def_id("post.fs"), POST_PROCESS_WITH_AUDIO.into())
        .unwrap();
    library
        .add_or_replace_node(
            &def_id("float_then_image.fs"),
            POST_PROCESS_WITH_FLOAT.into(),
        )
        .unwrap();
    library
        .add_or_replace_node(&def_id("crossfade.fs"), TRANSITION.into())
        .unwrap();
    library
        .add_or_replace_node(&def_id("broken.fs"), BROKEN.into())
        .unwrap();
    library
}

/// The document's copy of the test library's `name`, made if it has none.
pub fn copy(document: &mut Document, name: &str) -> SceneId {
    let library = library();
    let entry = library.find(&def_id(name)).unwrap();
    if let Some(id) = document.existing_copy(&Origin::of(entry).unwrap()) {
        return id;
    }
    let (copy, edits) = document.copy_of(entry, None).unwrap().unwrap();
    for edit in edits {
        edit.apply(document).unwrap();
    }
    let id = SceneId::new().unwrap();
    Edit::AddIsf {
        id,
        copy,
        definition: entry.definition.clone(),
    }
    .apply(document)
    .unwrap();
    id
}

/// Replaces the document's copy of `name` with `source`, as accepting the
/// library's newer version does.
pub fn update_copy(document: &mut Document, name: &str, source: &str) {
    let scene = document
        .isfs()
        .find(|(_, copy)| copy.origin.entry() == Some(&def_id(name)))
        .map(|(id, _)| id)
        .unwrap();
    let (entry, _) =
        LibraryEntry::parse(std::path::Path::new("nodes"), &def_id(name), source).unwrap();
    let (copy, edits) = document.copy_of(&entry, Some(scene)).unwrap().unwrap();
    for edit in edits {
        edit.apply(document).unwrap();
    }
    Edit::UpdateIsf {
        id: scene,
        copy,
        definition: entry.definition,
    }
    .apply(document)
    .unwrap();
}

/// A node running the document's copy of `name`, as a command would place.
pub fn scene_authored(document: &mut Document, name: &str) -> AuthoredNode {
    AuthoredNode::Scene(SceneNode {
        scene: copy(document, name),
    })
}

/// Every fixture below is an ISF, and `DtnIsf` names its output "image".
pub fn image_output(node: NodeId) -> egui_noodle::OutPin<NodeId> {
    egui_noodle::OutPin {
        node,
        output: output_id("image"),
    }
}

pub fn input(node: NodeId, name: &str) -> egui_noodle::InPin<NodeId> {
    egui_noodle::InPin {
        node,
        input: input_id(name),
    }
}

/// The document's first scene, made if it has none.
pub fn scene(document: &mut Document) -> SceneId {
    if let Some((id, _)) = document.scenes().next() {
        return id;
    }
    let id = SceneId::new().unwrap();
    Edit::AddScene {
        id,
        name: "Scene 1".to_owned(),
    }
    .apply(document)
    .unwrap();
    id
}

/// Adds a node the way a command would, through an edit.
pub fn place(document: &mut Document, minter: &mut NodeIdMinter, name: &str) -> NodeId {
    let id = minter.mint();
    Edit::AddNode {
        id,
        scene: scene(document),
        authored: scene_authored(document, name),
        pos: Pos2::ZERO,
    }
    .apply(document)
    .unwrap();
    id
}

pub fn wire(from: NodeId, to: NodeId, input_name: &str) -> Wire<NodeId> {
    Wire {
        from: image_output(from),
        to: input(to, input_name),
    }
}

pub fn add_wire(document: &mut Document, wire: Wire<NodeId>) {
    Edit::AddWire(wire).apply(document).unwrap();
}
