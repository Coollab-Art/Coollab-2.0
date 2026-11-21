//! Shader fixtures and shortcuts shared by the document, node-graph and
//! command tests.

use super::*;
use coollab_scenes::{Library, LibraryEntry, LibraryEntryId, SceneLibrary};
use egui::Pos2;
use egui_noodle::Wire;
use utils::Error;

pub const POST_PROCESS: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
{ "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

/// Declares an audio input *before* the image one, so a translation that
/// used positions in `meta.INPUTS` would wire the image to the wrong pin:
/// the compiler declares no pin for an audio input. Only for tests that never
/// run it: running it opens the machine's microphone, and a machine without
/// one (a CI runner) reports that as an error.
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

/// A generator taking a `long`, an enum of two options.
pub const MODES: &str = r#"/*
{
  "DESCRIPTION": "modes",
  "CATEGORIES": [],
  "INPUTS": [
{ "NAME": "mode", "TYPE": "long", "VALUES": [10, 20], "LABELS": ["Ten", "Twenty"], "DEFAULT": 10 }
  ]
}
*/
void main() { gl_FragColor = vec4(mode == 20 ? 1.0 : 0.0); }
"#;

/// Feeds itself back: each step adds 1/64 to the red of its `PERSISTENT`
/// buffer, so its red counts the steps it kept.
pub const TRAIL: &str = r#"/*
{
  "DESCRIPTION": "trail",
  "CATEGORIES": [],
  "INPUTS": [],
  "PASSES": [
    { "TARGET": "trail", "PERSISTENT": true },
    {}
  ]
}
*/
void main() {
    vec4 previous = IMG_THIS_PIXEL(trail);
    gl_FragColor = PASSINDEX == 0
        ? previous + vec4(1.0 / 64.0, 0.0, 0.0, 0.0)
        : vec4(previous.r, 0.0, 0.0, 1.0);
}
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

pub fn entry_id(name: &str) -> LibraryEntryId {
    LibraryEntryId {
        library: Library::Shipped,
        tab: "2D".into(),
        category: "Test".into(),
        name: name.into(),
    }
}

/// A spawner throwing particles up, `speed` fast: the library's
/// `spray.clbparticlerule`.
pub const SPRAY: &str = r#"
```json5
{
    inputs: [{id: "speed", type: {kind: "Number"}, default: 1.5}],
}
```

```wgsl
struct SpawnIn { element_id: u32 }
struct SpawnOut { velocity: Vec }
fn emit_count() -> u32 { return 2u; }
fn spawn(p: SpawnIn) -> SpawnOut { var up = Vec(); up.y = speed(); return SpawnOut(up); }
```
"#;

/// [`SPRAY`] with an input more, `size`, and the radius it gives.
pub const SPRAY_SIZED: &str = r#"
```json5
{
    inputs: [
        {id: "speed", type: {kind: "Number"}, default: 1.5},
        {id: "size", type: {kind: "Number"}, default: 0.05},
    ],
}
```

```wgsl
struct SpawnIn { element_id: u32 }
struct SpawnOut { velocity: Vec, radius: f32 }
fn emit_count() -> u32 { return 2u; }
fn spawn(p: SpawnIn) -> SpawnOut { var up = Vec(); up.y = speed(); return SpawnOut(up, size()); }
```
"#;

/// The library entry of the particle rule `text`, named `name`.
pub fn rule_entry(name: &str, text: &str) -> (LibraryEntry, Vec<Error>) {
    LibraryEntry::of_particle_rule(&entry_id(name), text).unwrap()
}

/// The library file `name` holding the ISF `source`, and its warnings.
pub fn isf_entry(name: &str, source: &str) -> (LibraryEntry, Vec<Error>) {
    LibraryEntry::read_isf_beside(std::path::Path::new("nodes"), &entry_id(name), source).unwrap()
}

pub fn library() -> SceneLibrary {
    let mut library = SceneLibrary::new("nodes").unwrap();
    library
        .add_or_replace_isf(&entry_id("generator.fs"), GENERATOR.into())
        .unwrap();
    library
        .add_or_replace_isf(&entry_id("post.fs"), POST_PROCESS.into())
        .unwrap();
    library
        .add_or_replace_isf(&entry_id("audio.fs"), POST_PROCESS_WITH_AUDIO.into())
        .unwrap();
    library
        .add_or_replace_isf(
            &entry_id("float_then_image.fs"),
            POST_PROCESS_WITH_FLOAT.into(),
        )
        .unwrap();
    library
        .add_or_replace_isf(&entry_id("broken.fs"), BROKEN.into())
        .unwrap();
    library
        .add_or_replace_isf(&entry_id("trail.fs"), TRAIL.into())
        .unwrap();
    library
        .add_or_replace_isf(&entry_id("modes.fs"), MODES.into())
        .unwrap();
    library.add_or_replace_entry(rule_entry("spray.clbparticlerule", SPRAY).0);
    library
}

/// The document's copy of the test library's `name`, made if it has none.
pub fn copy(document: &mut Document, name: &str) -> SceneId {
    let library = library();
    let entry = library.find(&entry_id(name)).unwrap();
    let version = NewVersion::of_entry(entry);
    if let Some(id) = document.existing_copy(&version.origin) {
        return id;
    }
    let (id, edits) = document.add_edits(name, version).unwrap();
    for edit in edits {
        edit.apply(document).unwrap();
    }
    id
}

/// Replaces the document's copy of `name` with `source`, as accepting the
/// library's newer version does.
pub fn update_copy(document: &mut Document, name: &str, source: &str) {
    let scene = document
        .copies_and_tables()
        .find(|(_, scene)| scene.origin().and_then(Origin::entry) == Some(&entry_id(name)))
        .map(|(id, _)| id)
        .unwrap();
    let (entry, _) = isf_entry(name, source);
    let version = NewVersion::of_entry(&entry);
    for edit in document.update_edits(scene, version).unwrap() {
        edit.apply(document).unwrap();
    }
}

/// A UiNode running the document's copy of `name`, as a command would place.
pub fn scene_kind(document: &mut Document, name: &str) -> UiNodeKind {
    UiNodeKind::Scene(SceneCall::new(copy(document, name)))
}

/// Every fixture below is an ISF, and an ISF names its output "image".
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
    if let Some((id, _, _)) = document.authored_scenes().next() {
        return id;
    }
    let id = new_scene_id().unwrap();
    Edit::AddScene {
        id,
        name: "Scene 1".to_owned(),
        spec: AuthoredSceneSpec::Graph,
    }
    .apply(document)
    .unwrap();
    id
}

/// Adds a UiNode the way a command would, through an edit.
pub fn place(document: &mut Document, minter: &mut NodeIdMinter, name: &str) -> NodeId {
    let id = minter.mint();
    Edit::AddNode {
        id,
        scene: scene(document),
        kind: scene_kind(document, name),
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
