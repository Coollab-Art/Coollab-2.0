//! Shader fixtures and shortcuts shared by the document, node-graph and
//! command tests.

use super::*;
use compiler::SharedModuleResolver;
use coollab_formats::{GRAPH_UI_NODE_PIN, shipped_modules};
use coollab_scenes::{EntryLocation, LibraryEntry, SceneLibrary};
use egui::Pos2;
use egui_noodle::{OutPin, Wire};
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
/// the compiler declares no pin for an audio input, which reads the audio
/// role instead.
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

/// A post-process whose `amount` sizes a buffer: a number the CPU reads, which no code computes.
pub const POST_PROCESS_SIZED_BY_A_FLOAT: &str = r#"/*
{
  "DESCRIPTION": "a buffer sized by a float",
  "CATEGORIES": [],
  "INPUTS": [
{ "NAME": "amount", "TYPE": "float", "DEFAULT": 64 },
{ "NAME": "inputImage", "TYPE": "image" }
  ],
  "PASSES": [{ "TARGET": "small", "WIDTH": "$amount", "HEIGHT": "$amount" }, {}]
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
/// `spray.clbbrick`.
pub const SPRAY: &str = r#"
```json5
{
    inputs: [{id: "speed", type: "Number", default: 1.5}],
    outputs: [
        {role: "emit_count"},
        {role: "spawn", type: {parameters: [{role: "element_id"}], returns: {role: "velocity"}}},
    ],
}
```

```wgsl
fn emit_count() -> u32 { return 2u; }
fn spawn(element_id: u32) -> Vector { var up = Vector(); up.y = speed(); return up; }
```
"#;

/// [`SPRAY`] with an input more, `size`, and the size its births are born with.
pub const SPRAY_SIZED: &str = r#"
```json5
{
    inputs: [
        {id: "speed", type: "Number", default: 1.5},
        {id: "size", type: "Number", default: 0.05},
    ],
    outputs: [
        {role: "emit_count"},
        {role: "spawn", type: {parameters: [{role: "element_id"}], returns: {members: [{role: "velocity"}, {role: "base_size"}]}}},
    ],
}
```

```wgsl
struct Spawned { velocity: Vector, base_size: Vector }
fn emit_count() -> u32 { return 2u; }
fn spawn(element_id: u32) -> Spawned { var up = Vector(); up.y = speed(); return Spawned(up, Vector(size())); }
```
"#;

/// [`SPRAY`] setting where its particles start too, at the origin.
pub const SPRAY_POSITIONED: &str = r#"
```json5
{
    inputs: [{id: "speed", type: "Number", default: 1.5}],
    outputs: [
        {role: "emit_count"},
        {role: "spawn", type: {parameters: [{role: "element_id"}], returns: {members: [{role: "position"}, {role: "velocity"}]}}},
    ],
}
```

```wgsl
struct Spawned { position: Vector, velocity: Vector }
fn emit_count() -> u32 { return 2u; }
fn spawn(element_id: u32) -> Spawned { var up = Vector(); up.y = speed(); return Spawned(Vector(), up); }
```
"#;

/// A spawner giving birth where the user clicks, here at the origin: the
/// library's `click.clbbrick`, its doc saying so.
pub const CLICK: &str = r#"
```md
Gives birth where the user *clicks*.
```

```json5
{
    outputs: [{role: "emit_count"}, {role: "spawn", type: {returns: {role: "position"}}}],
}
```

```wgsl
fn emit_count() -> u32 { return 1u; }
fn spawn() -> Vector { return Vector(); }
```
"#;

/// Sets where every newborn starts: the library's
/// `sphere.clbbrick`.
pub const SPHERE: &str = r#"
```json5
{
    inputs: [{id: "radius", type: "Number", default: 0.5}],
    outputs: [{role: "init", type: {parameters: [{role: "element_id"}], returns: {role: "position"}}}],
}
```

```wgsl
fn init(element_id: u32) -> Vector { var at = Vector(); at.x = radius(); return at; }
```
"#;

/// Kills the particles older than a second: the library's
/// `kill_old.clbbrick`.
pub const KILL_OLD: &str = r#"
```json5
{
    outputs: [{role: "kill", type: {parameters: [{role: "age"}]}}],
}
```

```wgsl
fn kill(age: f32) -> bool { return age > 1.0; }
```
"#;

/// Makes every newborn live forever: the library's
/// `never_die.clbbrick`.
pub const NEVER_DIE: &str = r#"
```json5
{
    outputs: [{role: "init", type: {returns: {role: "lifetime"}}}],
}
```

```wgsl
fn init() -> f32 { return 3.4028235e38; }
```
"#;

/// Pulls every particle down, `strength` hard: the library's
/// `gravity.clbbrick`.
pub const GRAVITY: &str = r#"
```json5
{
    inputs: [{id: "strength", type: "Number", default: 1.0}],
    outputs: [{role: "force"}],
}
```

```wgsl
fn force() -> Vector { var down = Vector(); down.y = -strength(); return down; }
```
"#;

/// A force pulling the particles onto a shape, a Disk until another is picked: a rule placing a
/// function.
pub const ATTRACT: &str = r#"
```json5
{
    inputs: [{id: "shape", type: {parameters: ["Position2D"], returns: "SignedDistance"}}],
    outputs: [{role: "force", type: {parameters: [{role: "position"}]}}],
}
```

```wgsl
fn force(position: Vector) -> Vector {
    var pull = Vector();
    pull.x = -shape(position.xy) * position.x;
    pull.y = -shape(position.xy) * position.y;
    return pull;
}
```
"#;

/// [`SPHERE`] edited: every newborn starts twice as far.
pub const SPHERE_FARTHER: &str = r#"
```json5
{
    inputs: [{id: "radius", type: "Number", default: 0.5}],
    outputs: [{role: "init", type: {parameters: [{role: "element_id"}], returns: {role: "position"}}}],
}
```

```wgsl
fn init(element_id: u32) -> Vector { var at = Vector(); at.x = 2.0 * radius(); return at; }
```
"#;

/// A disk: a stand-in for the shipped `Shapes/Disk.clbbrick`, `coollab::Disk` in the test
/// library ([`library`]).
pub const DISK_BRICK: &str = r#"
```json5
{
    inputs: [{id: "radius", type: {value_type: "Length"}, default: 0.5}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - radius();
}
```
"#;

/// A stand-in for the shipped `Math/Keyframes.clbbrick`, importing no module: the value of the
/// key `t` falls on, a function of its `t` with nothing wired into it - the Inspector's keyframe
/// editor plots it.
pub const KEYFRAMED_BRICK: &str = r#"
```json5
{
    inputs: [
        {id: "t", type: "Number", default: 0, role: "modifier.input"},
        {
            id: "keys",
            type: "KeyframeTable<Number>",
            default: [
                {position: 0, value: 0, interpolation: "Linear"},
                {position: 1, value: 1, interpolation: "Linear"},
            ],
        },
    ],
    outputs: [{id: "main", type: "Number", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 {
    let count = keys_count();
    if count == 0u {
        return 0.0;
    }
    return keys_value(min(u32(max(t(), 0.0) * f32(count)), count - 1u));
}
```
"#;

/// A stand-in for the shipped `Images/Color Ramp.clbbrick`, importing no module: the colour of
/// the key a pixel's x falls on, its keys a table its UiNode holds.
pub const KEYED_BRICK: &str = r#"
```json5
{
    inputs: [
        {
            id: "keys",
            type: "KeyframeTable<Color>",
            space: "linear_srgb",
            alpha: "Premultiplied",
            default: [
                {position: 0, value: {r: 0, g: 0, b: 0, a: 1}, interpolation: "Linear"},
                {position: 1, value: {r: 1, g: 1, b: 1, a: 1}, interpolation: "Linear"},
            ],
        },
    ],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    let count = keys_count();
    let row = min(u32(max(p.x * 0.5 + 0.5, 0.0) * f32(count)), count - 1u);
    return keys_value(row);
}
```
"#;

/// A stand-in for the shipped `Shapes/Outline.clbbrick`, `coollab::Outline` in the test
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
    inputs: [{id: "size", type: "Length", default: 0.4}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return max(abs(p.x), abs(p.y)) - size();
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
    inputs: [{id: "curve", type: {parameters: ["Number"], returns: "Number"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return abs(p.y - curve(p.x));
}
```
"#;

/// Concentric rings, as many as its `count`, which is never negative: an input declaring a
/// domain.
pub const RINGS_BRICK: &str = r#"
```json5
{
    inputs: [{id: "count", type: "Integer", default: 3, domain: {min: {Inclusive: 0}, max: "Unbounded"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    let spacing = 1.0 / f32(count() + 1);
    return abs(fract(length(p) / spacing) - 0.5) * spacing;
}
```
"#;

/// A constant number, computed by code: a value to wire into a Sine's `x`.
pub const HALF_BRICK: &str = r#"
```json5
{
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 {
    return 0.5;
}
```
"#;

/// The fraction of a second of the time it is given: a Brick reading its caller's clock.
pub const CLOCK_BRICK: &str = r#"
```json5
{
    inputs: [{id: "time", type: "TimePoint", role: "current_time"}],
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 {
    return fract(time());
}
```
"#;

/// A blend of colours whose main pins are named otherwise than Normal's: what picking it in place
/// of Normal moves the wires onto.
pub const LAYERED_BRICK: &str = r#"
```json5
{
    inputs: [
        {id: "top", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.over"},
        {id: "bottom", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.under"},
        {id: "opacity", type: "Number", default: 1, role: "blend.opacity"},
    ],
    outputs: [{id: "layered", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.output"}],
}
```

```wgsl
fn layered() -> vec4f {
    return mix(bottom(), top() + bottom() * (1.0 - top().a), opacity());
}
```
"#;

/// The library entry of the Brick `text`, its file at `path`.
pub fn brick_entry(path: &str, text: &str) -> LibraryEntry {
    LibraryEntry::of_brick(&location(path), text, &SharedModuleResolver::none())
        .unwrap()
        .0
}

/// The library entry of the Brick playing simulation roles `text`, its file at `path`.
pub fn rule_entry(path: &str, text: &str) -> (LibraryEntry, Vec<Error>) {
    LibraryEntry::of_brick(&location(path), text, &SharedModuleResolver::none()).unwrap()
}

/// The library file at `path` holding the ISF `source`, and its warnings.
pub fn isf_entry(path: &str, source: &str) -> (LibraryEntry, Vec<Error>) {
    LibraryEntry::read_isf_beside(std::path::Path::new("nodes"), &location(path), source).unwrap()
}

/// [`isf_entry`], with the vertex shader `vertex` beside it.
pub fn isf_entry_with_vertex_shader(
    path: &str,
    source: &str,
    vertex: &str,
) -> (LibraryEntry, Vec<Error>) {
    let root = tempfile::tempdir().unwrap();
    let vertex_file = location(path)
        .path_in(root.path())
        .unwrap()
        .with_extension("vs");
    utils::create_folder(vertex_file.parent().unwrap()).unwrap();
    std::fs::write(vertex_file, vertex).unwrap();
    LibraryEntry::read_isf_beside(root.path(), &location(path), source).unwrap()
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
        .add_or_replace_isf(
            &location("sized_by_a_float.fs"),
            POST_PROCESS_SIZED_BY_A_FLOAT.into(),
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
    library.add_or_replace_entry(rule_entry("spray.clbbrick", SPRAY).0);
    library.add_or_replace_entry(rule_entry("sized.clbbrick", SPRAY_SIZED).0);
    library.add_or_replace_entry(rule_entry("click.clbbrick", CLICK).0);
    library.add_or_replace_entry(rule_entry("sphere.clbbrick", SPHERE).0);
    library.add_or_replace_entry(rule_entry("kill_old.clbbrick", KILL_OLD).0);
    library.add_or_replace_entry(rule_entry("never_die.clbbrick", NEVER_DIE).0);
    library.add_or_replace_entry(rule_entry("gravity.clbbrick", GRAVITY).0);
    library.add_or_replace_entry(rule_entry("attract.clbbrick", ATTRACT).0);
    library.add_or_replace_entry(brick_entry("Bricks/Disk.clbbrick", DISK_BRICK));
    library.add_or_replace_entry(brick_entry("Bricks/Outline.clbbrick", OUTLINE_BRICK));
    for (path, text) in [
        ("Bricks/Square.clbbrick", SQUARE_BRICK),
        ("Bricks/Sine.clbbrick", SINE_BRICK),
        ("Bricks/Plot.clbbrick", PLOT_BRICK),
        ("Bricks/Half.clbbrick", HALF_BRICK),
        ("Bricks/Clock.clbbrick", CLOCK_BRICK),
        ("Bricks/Rings.clbbrick", RINGS_BRICK),
        ("Bricks/Keyed.clbbrick", KEYED_BRICK),
        ("Bricks/Keyframed.clbbrick", KEYFRAMED_BRICK),
    ] {
        library.add_or_replace_entry(brick_entry(path, text));
    }
    // What a Sprites draws by default, which adding a particle scene copies along.
    for (path, text) in [
        (
            "Bricks/Soft Shape.clbbrick",
            include_str!("../../res/Library/Shapes/Soft Shape.clbbrick"),
        ),
        (
            "Particles/Particle Shape.clbbrick",
            include_str!("../../res/Library/Particles/Particle Shape.clbbrick"),
        ),
        // Their space picked by an input (`tests::ui_costs`); the generic Mix refusing a colour
        // (`tests::nodes_menu`).
        (
            "Bricks/Mix Colors.clbbrick",
            include_str!("../../res/Library/Images/Mix Colors.clbbrick"),
        ),
        (
            "Bricks/Mix.clbbrick",
            include_str!("../../res/Library/Math/Mix.clbbrick"),
        ),
        (
            "Bricks/Color Ramp.clbbrick",
            include_str!("../../res/Library/Images/Color Ramp.clbbrick"),
        ),
        // The default function of Color Ramp's `t`.
        (
            "Bricks/Linear Gradient.clbbrick",
            include_str!("../../res/Library/Images/Linear Gradient.clbbrick"),
        ),
        // Blends of colours, one group, and a shape blend, which is none (`tests::grouped_nodes`).
        (
            "Bricks/Normal.clbbrick",
            include_str!("../../res/Library/Images/Normal Blend.clbbrick"),
        ),
        (
            "Bricks/Screen.clbbrick",
            include_str!("../../res/Library/Images/Screen Blend.clbbrick"),
        ),
        ("Bricks/Layered.clbbrick", LAYERED_BRICK),
        (
            "Bricks/Union.clbbrick",
            include_str!("../../res/Library/Shapes/Union.clbbrick"),
        ),
        // A modifier of a position.
        (
            "Bricks/Rotate.clbbrick",
            include_str!("../../res/Library/Transforms/Rotate.clbbrick"),
        ),
        // The default function of Rotate's point, of an effect's image, and of a transition's From.
        (
            "Bricks/Checkerboard.clbbrick",
            include_str!("../../res/Library/Images/Checkerboard.clbbrick"),
        ),
        // The default function of a transition's To.
        (
            "Bricks/Radial Gradient.clbbrick",
            include_str!("../../res/Library/Images/Radial Gradient.clbbrick"),
        ),
        // The default function of an image playing no part.
        (
            "Bricks/Transparent.clbbrick",
            include_str!("../../res/Library/Images/Transparent.clbbrick"),
        ),
    ] {
        let entry = LibraryEntry::of_brick(&location(path), text, &shipped_modules()).unwrap();
        library.add_or_replace_entry(entry.0);
    }
    for (path, text) in [
        (
            "Modules/particle_shape.wgsl",
            include_str!("../../res/Library/Modules/particle_shape.wgsl"),
        ),
        (
            "Modules/keyframe_table.wgsl",
            include_str!("../../res/Library/Modules/keyframe_table.wgsl"),
        ),
        (
            "Modules/extrapolation.wgsl",
            include_str!("../../res/Library/Modules/extrapolation.wgsl"),
        ),
        // What the blend modes import.
        (
            "Modules/blend.wgsl",
            include_str!("../../res/Library/Modules/blend.wgsl"),
        ),
        // What the shape blends import.
        (
            "Modules/shape_edges.wgsl",
            include_str!("../../res/Library/Modules/shape_edges.wgsl"),
        ),
    ] {
        library.add_or_replace_entry(LibraryEntry::of_module(&location(path), text).unwrap());
    }
    library.finish_loading();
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
    document.land_wanted_on_this_thread().unwrap();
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
    document.land_wanted_on_this_thread().unwrap();
}

/// A UiNode running the document's copy of `name`, as a command would place.
pub fn scene_kind(document: &mut Document, name: &str) -> StoredKind {
    StoredKind::placing_scene(copy(document, name))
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

/// The document's first graph scene, made if it has none.
pub fn scene(document: &mut Document) -> SceneId {
    if let Some((id, _, _)) = document.graph_scenes().next() {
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
pub fn place(document: &mut Document, minter: &mut AuthoredIdMinter, name: &str) -> NodeId {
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
    Edit::AddWire {
        wire,
        conversion: None,
    }
    .apply(document)
    .unwrap();
}

/// The one pin of an Input UiNode of a graph scene, its output.
pub fn input_ui_node_pin(node: NodeId) -> OutPin<NodeId> {
    OutPin {
        node,
        output: output_id(GRAPH_UI_NODE_PIN),
    }
}
