//! Shader fixtures and shortcuts shared by the document, node-graph and
//! command tests.

use super::*;
use compiler::SharedModuleResolver;
use coollab_scenes::{EntryLocation, LibraryEntry, SceneLibrary};
use egui::Pos2;
use egui_noodle::Wire;
use scene_format::EntryMetadata;
use slots::{LibraryEntryId, Package};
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

/// The file at `path` in the shipped library.
pub fn location(path: &str) -> EntryLocation {
    EntryLocation::File {
        package: Package::Coollab,
        path: path.into(),
    }
}

/// The id of the shipped file at `path`, declaring none: its name without the extension, in the
/// package `coollab`.
pub fn entry_id(path: &str) -> LibraryEntryId {
    LibraryEntry::derive_id(&location(path), None).unwrap()
}

/// A spawner throwing particles up, `speed` fast: the library's
/// `spray.clbparticlerule`.
pub const SPRAY: &str = r#"
```json5
{
    inputs: [{id: "speed", type: {value_type: "Number"}, default: 1.5}],
}
```

```wgsl
struct SpawnIn { element_id: u32 }
struct SpawnOut { velocity: Vec }
fn emit_count() -> u32 { return 2u; }
fn spawn(p: SpawnIn) -> SpawnOut { var up = Vec(); up.y = speed(); return SpawnOut(up); }
```
"#;

/// [`SPRAY`] with an input more, `size`, and the size its births are born with.
pub const SPRAY_SIZED: &str = r#"
```json5
{
    inputs: [
        {id: "speed", type: {value_type: "Number"}, default: 1.5},
        {id: "size", type: {value_type: "Number"}, default: 0.05},
    ],
}
```

```wgsl
struct SpawnIn { element_id: u32 }
struct SpawnOut { velocity: Vec, base_size: Vec }
fn emit_count() -> u32 { return 2u; }
fn spawn(p: SpawnIn) -> SpawnOut { var up = Vec(); up.y = speed(); return SpawnOut(up, Vec(size())); }
```
"#;

/// [`SPRAY`] setting where its particles start too, at the origin.
pub const SPRAY_POSITIONED: &str = r#"
```json5
{
    inputs: [{id: "speed", type: {value_type: "Number"}, default: 1.5}],
}
```

```wgsl
struct SpawnIn { element_id: u32 }
struct SpawnOut { position: Vec, velocity: Vec }
fn emit_count() -> u32 { return 2u; }
fn spawn(p: SpawnIn) -> SpawnOut { var up = Vec(); up.y = speed(); return SpawnOut(Vec(), up); }
```
"#;

/// A spawner giving birth where the user clicks, here at the origin: the
/// library's `click.clbparticlerule`, its doc saying so.
pub const CLICK: &str = r#"
```md
Gives birth where the user *clicks*.
```

```json5
{}
```

```wgsl
struct SpawnOut { position: Vec }
fn emit_count() -> u32 { return 1u; }
fn spawn() -> SpawnOut { return SpawnOut(Vec()); }
```
"#;

/// Sets where every newborn starts: the library's
/// `sphere.clbparticlerule`.
pub const SPHERE: &str = r#"
```json5
{
    inputs: [{id: "radius", type: {value_type: "Number"}, default: 0.5}],
}
```

```wgsl
struct InitIn { element_id: u32 }
struct InitOut { position: Vec }
fn init(p: InitIn) -> InitOut { var at = Vec(); at.x = radius(); return InitOut(at); }
```
"#;

/// Kills the particles older than a second: the library's
/// `kill_old.clbparticlerule`.
pub const KILL_OLD: &str = r#"
```json5
{}
```

```wgsl
struct KillIn { age: f32 }
fn kill(p: KillIn) -> bool { return p.age > 1.0; }
```
"#;

/// Makes every newborn live forever: the library's
/// `never_die.clbparticlerule`.
pub const NEVER_DIE: &str = r#"
```json5
{}
```

```wgsl
struct InitOut { lifetime: f32 }
fn init() -> InitOut { return InitOut(3.4028235e38); }
```
"#;

/// Pulls every particle down, `strength` hard: the library's
/// `gravity.clbparticlerule`.
pub const GRAVITY: &str = r#"
```json5
{
    inputs: [{id: "strength", type: {value_type: "Number"}, default: 1.0}],
}
```

```wgsl
struct ForceOut { force: Vec }
fn force() -> ForceOut { var down = Vec(); down.y = -strength(); return ForceOut(down); }
```
"#;

/// [`SPHERE`] edited: every newborn starts twice as far.
pub const SPHERE_FARTHER: &str = r#"
```json5
{
    inputs: [{id: "radius", type: {value_type: "Number"}, default: 0.5}],
}
```

```wgsl
struct InitIn { element_id: u32 }
struct InitOut { position: Vec }
fn init(p: InitIn) -> InitOut { var at = Vec(); at.x = 2.0 * radius(); return InitOut(at); }
```
"#;

/// A disk: a stand-in for the shipped `Bricks/Disk.clbbrick`, `coollab::Disk` in the test
/// library ([`library`]).
pub const DISK_BRICK: &str = r#"
```json5
{
    inputs: [{id: "radius", type: {value_type: "Length"}, default: 0.5}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - radius();
}
```
"#;

/// A stand-in for the shipped `Bricks/Outline.clbbrick`, `coollab::Outline` in the test
/// library ([`library`]). Its shape, a role input, declares no default: it takes its
/// ValueType's, `coollab::Disk`, lifted.
pub const OUTLINE_BRICK: &str = r#"
```json5
{
    inputs: [
        {id: "shape", type: "SignedDistance", role: "modifier.input"},
        {id: "thickness", type: "Length", default: 0.05},
    ],
    outputs: [{id: "main", type: "SignedDistance", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 {
    return abs(shape()) - thickness();
}
```
"#;

/// A shape other than the Disk, for an Outline's shape to pick.
pub const SQUARE_BRICK: &str = r#"
```json5
{
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return max(abs(p.x), abs(p.y)) - 0.4;
}
```
"#;

/// A number of its role input `x`, which no function stands in for: passed as the function of
/// `x` where one is read.
pub const SINE_BRICK: &str = r#"
```json5
{
    inputs: [
        {id: "x", type: "Number", default: 0, role: "modifier.input"},
        {id: "amplitude", type: "Number", default: 0.2},
    ],
    outputs: [{id: "main", type: "Number", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 {
    return amplitude() * sin(x() * 10.0);
}
```
"#;

/// A curve drawn: reads a function of a number, which a Sine is passed as.
pub const PLOT_BRICK: &str = r#"
```json5
{
    inputs: [{id: "curve", type: {parameters: [{id: "t", type: "Number"}], returns: "Number"}}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return abs(p.y - curve(p.x));
}
```
"#;

/// A constant number, computed by code: a value to wire into a Sine's `x`.
pub const HALF_BRICK: &str = r#"
```json5
{
    outputs: [{id: "main", type: "Number"}],
}
```

```wgsl
fn main() -> f32 {
    return 0.5;
}
```
"#;

/// The library entry of the Brick `text`, its file at `path`.
pub fn brick_entry(path: &str, text: &str) -> LibraryEntry {
    LibraryEntry::of_brick(&location(path), text, &SharedModuleResolver::none())
        .unwrap()
        .0
}

/// The library entry of the particle rule `text`, its file at `path`.
pub fn rule_entry(path: &str, text: &str) -> (LibraryEntry, Vec<Error>) {
    LibraryEntry::of_particle_rule(&location(path), text).unwrap()
}

/// The library file at `path` holding the ISF `source`, and its warnings.
pub fn isf_entry(path: &str, source: &str) -> (LibraryEntry, Vec<Error>) {
    LibraryEntry::read_isf_beside(std::path::Path::new("nodes"), &location(path), source).unwrap()
}

pub fn library() -> SceneLibrary {
    let mut library = SceneLibrary::new("nodes").unwrap();
    library
        .add_or_replace_isf(&location("generator.fs"), GENERATOR.into())
        .unwrap();
    library
        .add_or_replace_isf(&location("post.fs"), POST_PROCESS.into())
        .unwrap();
    library
        .add_or_replace_isf(&location("audio.fs"), POST_PROCESS_WITH_AUDIO.into())
        .unwrap();
    library
        .add_or_replace_isf(
            &location("float_then_image.fs"),
            POST_PROCESS_WITH_FLOAT.into(),
        )
        .unwrap();
    library
        .add_or_replace_isf(&location("broken.fs"), BROKEN.into())
        .unwrap();
    library
        .add_or_replace_isf(&location("trail.fs"), TRAIL.into())
        .unwrap();
    library
        .add_or_replace_isf(&location("modes.fs"), MODES.into())
        .unwrap();
    library.add_or_replace_entry(rule_entry("spray.clbparticlerule", SPRAY).0);
    library.add_or_replace_entry(rule_entry("sized.clbparticlerule", SPRAY_SIZED).0);
    library.add_or_replace_entry(rule_entry("click.clbparticlerule", CLICK).0);
    library.add_or_replace_entry(rule_entry("sphere.clbparticlerule", SPHERE).0);
    library.add_or_replace_entry(rule_entry("kill_old.clbparticlerule", KILL_OLD).0);
    library.add_or_replace_entry(rule_entry("never_die.clbparticlerule", NEVER_DIE).0);
    library.add_or_replace_entry(rule_entry("gravity.clbparticlerule", GRAVITY).0);
    library.add_or_replace_entry(brick_entry("Bricks/Disk.clbbrick", DISK_BRICK));
    library.add_or_replace_entry(brick_entry("Bricks/Outline.clbbrick", OUTLINE_BRICK));
    for (path, text) in [
        ("Bricks/Square.clbbrick", SQUARE_BRICK),
        ("Bricks/Sine.clbbrick", SINE_BRICK),
        ("Bricks/Plot.clbbrick", PLOT_BRICK),
        ("Bricks/Half.clbbrick", HALF_BRICK),
    ] {
        library.add_or_replace_entry(brick_entry(path, text));
    }
    library
}

/// The document's copy of the test library's file at `name`, made if it has none.
pub fn copy(document: &mut Document, name: &str) -> SceneId {
    let library = library();
    let entry = library.find(&entry_id(name)).unwrap();
    let version = NewVersion::of_entry(entry);
    let (id, edits) = document
        .copy_edits(entry.display_name(), version, &library)
        .unwrap();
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
    for edit in document
        .update_edits(vec![(scene, version)], &library())
        .unwrap()
    {
        edit.apply(document).unwrap();
    }
}

/// A UiNode running the document's copy of `name`, as a command would place.
pub fn scene_kind(document: &mut Document, name: &str) -> UiNodeKind {
    UiNodeKind::Scene(PlacedScene::new(copy(document, name)))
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
        metadata: EntryMetadata::default(),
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
