use super::*;
use crate::{
    BrickText, GRAPH_UI_NODE_PIN, GraphScene, InputDeclaration, OutputDeclaration,
    ValueDeclaration, default_function_input,
};
use compiler::SharedModuleResolver;
use compiler::pin::PinType;
use runtime::operations::prelude::{OpReadTable, Operation};
use runtime::{TableCellsSource, TableId};
use slots::{
    ArchetypePart, ArgumentUse, Carrier, EditingSpec, Form, LeafType, LibraryEntryId, Member,
    NotAnArgument, RadianceToColor, ReadOut, Route, ValueType,
};
use std::collections::BTreeMap;

const DISK_ID: SceneId = SceneId::from_raw(30);
/// The library entry the inputs below default to, resolved to the Disk.
const DISK_ENTRY: &str = "coollab::Disk";
const OUTLINE_ID: SceneId = SceneId::from_raw(31);

const DISK: &str = r#"
```json5
{
    inputs: [{id: "radius", type: "Number", default: 0.5}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - radius();
}
```
"#;

const OUTLINE: &str = r#"
```json5
{
    inputs: [
        {id: "shape", type: "SignedDistance", role: "modifier.input", default: "coollab::Disk"},
        {id: "thickness", type: "Number", default: 0.05},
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

/// The ISFs, a Disk and an Outline.
fn brick_scenes() -> Scenes {
    let mut scenes = scenes();
    for (id, name, text) in [(DISK_ID, "Disk", DISK), (OUTLINE_ID, "Outline", OUTLINE)] {
        scenes.insert_keeping_compiles(brick_scene(id, name, text));
    }
    scenes
}

/// The Brick `text`, `id` named `name`, importing nothing.
pub(super) fn brick_scene(id: SceneId, name: &str, text: &str) -> Scene {
    let source = BrickText::new(text.to_owned()).with_modules(SharedModuleResolver::none());
    Scene::from_source(id, name, SceneHashes::of_whole_source(0), source)
}

/// [`brick_scenes`], the Outline's unwired shape input placing `default`.
fn brick_scenes_with_outline_default(default: SceneId) -> Scenes {
    let mut scenes = brick_scenes();
    let defaults = BTreeMap::from([(DISK_ENTRY.parse().unwrap(), default)]);
    scenes.insert_keeping_compiles(
        brick_scene(OUTLINE_ID, "Outline", OUTLINE).with_owned_entry_copies(defaults),
    );
    scenes
}

/// Whether the entry function calls a scene.
fn calls_a_scene(executable: &Executable) -> bool {
    (executable.entry_function().code.operations.iter())
        .any(|operation| matches!(operation, Operation::Call(_)))
}

/// A shape wired into a Brick reading one crosses its call as code, spliced into the Brick's;
/// each unwired value input is read from the value store, a uniform: editing it never recompiles.
#[test]
fn a_shape_into_a_brick_reading_one_crosses_its_call_as_code() {
    let (disk, outline) = (ui_node(DISK_ID, "disk"), ui_node(OUTLINE_ID, "outline"));
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![disk.clone(), outline.clone()],
            vec![connection(0, "main", 1, "shape")],
        ),
        shown: UiNodeIndex(1),
    };
    let executable = compile_against(&previewed, &brick_scenes()).unwrap();
    assert!(calls_a_scene(&executable));
    let mut read = unwired_inputs_read(&executable);
    read.sort();
    let mut expected = vec![
        (disk.id().as_authored(), "radius".to_owned()),
        (outline.id().as_authored(), "thickness".to_owned()),
    ];
    expected.sort();
    assert_eq!(read, expected);
}

/// An unwired role input of a shape places its type's default, the project's copy of the Disk,
/// lifted into it: a UiNode the Outline owns, whose radius the user edits beside the Outline's
/// thickness. A project holding no copy of it is told so.
#[test]
fn an_unwired_shape_input_places_the_projects_copy_of_its_default() {
    let outline = ui_node(OUTLINE_ID, "outline");
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![outline.clone()], vec![]),
        shown: UiNodeIndex(0),
    };
    assert!(compile_against(&previewed, &brick_scenes()).is_err());
    let scenes = brick_scenes_with_outline_default(DISK_ID);
    let executable = compile_against(&previewed, &scenes).unwrap();
    assert!(calls_a_scene(&executable));
    let disk = owned_id(
        Producer::UiNode(outline.id()),
        &SlotId::new("shape").unwrap(),
        DISK_ID,
    );
    assert_eq!(
        unwired_inputs_read(&executable),
        [
            (disk.as_authored(), "radius".to_owned()),
            (outline.id().as_authored(), "thickness".to_owned())
        ]
    );
}

/// A default whose own default is itself is refused, rather than placed forever.
#[test]
fn a_default_function_placing_itself_is_refused() {
    let scenes = brick_scenes_with_outline_default(OUTLINE_ID);
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(OUTLINE_ID, "outline")], vec![]),
        shown: UiNodeIndex(0),
    };
    assert!(compile_against(&previewed, &scenes).is_err());
}

/// An ISF reads its image as a function: the shape composes into it, drawn as a colour.
#[test]
fn a_shape_into_an_isf_image_input_composes() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(DISK_ID, "disk"), ui_node(POST_ID, "post")],
            vec![connection(0, "main", 1, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    compile_against(&previewed, &brick_scenes()).unwrap();
}

/// An ISF gathering texels, which no read function expresses, is a function all the same: the
/// shape wired into it is baked into the texture it gathers from, which its other reads read too.
#[test]
fn a_shape_into_an_isf_gathering_texels_composes() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(DISK_ID, "disk"), ui_node(POST_GATHERING_ID, "post")],
            vec![connection(0, "main", 1, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    let scenes = brick_scenes();
    let interface = scenes.interface(POST_GATHERING_ID).unwrap();
    let output = interface.outputs[0].contract.leaf().unwrap();
    assert_eq!(output.carrier(), Carrier::Code);
    compile_against(&previewed, &scenes).unwrap();
}

/// An ISF with a vertex shader of its own gathering texels is a pass, reading the texture of the
/// shape wired into it, baked, beside its read functions.
#[test]
fn a_shape_into_an_isf_pass_gathering_texels_compiles() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![
                ui_node(DISK_ID, "disk"),
                ui_node(POST_GATHERING_PASS_ID, "post"),
            ],
            vec![connection(0, "main", 1, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    let scenes = brick_scenes();
    let interface = scenes.interface(POST_GATHERING_PASS_ID).unwrap();
    let output = interface.outputs[0].contract.leaf().unwrap();
    assert_eq!(output.carrier(), Carrier::Data);
    compile_against(&previewed, &scenes).unwrap();
}

/// A shape into an ISF's image input it reads as a stored image is baked where the wire chose,
/// which the ISF's call takes in place of its own source: the producer's size, which a function has none of. A choice no
/// longer offered is a warning, and bakes where the input says.
#[test]
fn a_resolution_chosen_on_a_wire_is_what_its_input_bakes_at() {
    use compiler::ir::HirCall;
    use compiler::pin::InputPinView;
    use slots::{Conversion, ResolutionSource};
    let baked_at = |resolution| {
        let previewed = Previewed {
            graph: UiGraph::new(
                GRAPH_ID,
                vec![
                    ui_node(DISK_ID, "disk"),
                    ui_node(POST_BY_TEXTURE_ID, "post"),
                ],
                vec![UiConnection {
                    conversion: Some(Conversion {
                        resolution: Some(resolution),
                        ..Conversion::default()
                    }),
                    ..connection(0, "main", 1, "input_image")
                }],
            ),
            shown: UiNodeIndex(1),
        };
        let (graph, warnings) = build_preview(&previewed, &brick_scenes()).unwrap();
        let input = (graph.nodes().iter())
            .filter_map(|node| node.as_any().downcast_ref::<HirCall>())
            .find_map(|call| (call.arguments().iter()).find(|pin| pin.name == "input_image"))
            .unwrap();
        let resolution = input.root_storage().unwrap().resolution.clone();
        (resolution, warnings.len())
    };
    assert_eq!(
        baked_at(ResolutionSource::RenderSize),
        (ResolutionSource::RenderSize, 0)
    );
    let from_no_input = ResolutionSource::FromInput(SlotId::new("size").unwrap());
    assert_eq!(baked_at(from_no_input), (ResolutionSource::Native, 1));
}

/// A graph's output crosses into its caller: a shape wired into an image Output is baked.
#[test]
fn a_shape_into_an_image_output_is_baked() {
    let output = OutputDeclaration {
        id: SlotId::new("image").unwrap(),
        label: "image".to_owned(),
        slot_type: SlotType::function_of_a_position_2d(ValueType::Color),
        archetype_part: None,
    };
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![
                ui_node(DISK_ID, "disk"),
                ui_node_of(StoredKind::Output(output), "image output"),
            ],
            vec![connection(0, "main", 1, GRAPH_UI_NODE_PIN)],
        ),
        shown: UiNodeIndex(1),
    };
    compile_against(&previewed, &brick_scenes()).unwrap();
}

const HALF_ID: SceneId = SceneId::from_raw(32);
const CURVE_ID: SceneId = SceneId::from_raw(33);
const WHITE_ID: SceneId = SceneId::from_raw(34);
const CHILD_ID: SceneId = SceneId::from_raw(35);

/// A Brick computing a single value: a number, which no pixel spreads.
const HALF: &str = r#"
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

/// A Brick computing a single value: a colour.
const WHITE: &str = r#"
```json5
{
    outputs: [{id: "main", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "generator.output"}],
}
```

```wgsl
fn main() -> vec4f {
    return vec4f(1.0);
}
```
"#;

/// Reads a function of a position no function stands in for while unwired.
const CURVE: &str = r#"
```json5
{
    inputs: [{id: "curve", type: {parameters: ["Position2D"], returns: "Number"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return curve(p);
}
```
"#;

/// [`brick_scenes`], with [`HALF`], [`WHITE`] and [`CURVE`].
fn more_brick_scenes() -> Scenes {
    let mut scenes = brick_scenes();
    for (id, name, text) in [
        (HALF_ID, "Half", HALF),
        (WHITE_ID, "White", WHITE),
        (CURVE_ID, "Curve", CURVE),
    ] {
        scenes.insert_keeping_compiles(brick_scene(id, name, text));
    }
    scenes
}

/// A Brick computing a single value previewed alone fills the image.
#[test]
fn a_brick_computing_a_single_value_shown_alone_fills_the_image() {
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(WHITE_ID, "white")], vec![]),
        shown: UiNodeIndex(0),
    };
    compile_against(&previewed, &more_brick_scenes()).unwrap();
}

/// A Brick computing a single value wired into an ISF's number is called by the function the ISF
/// is, as a Brick's input calls it. Into a number read on the CPU, it is refused
/// (`built_in`'s `a_single_value_of_code_into_an_input_read_on_the_cpu_is_refused`).
#[test]
fn a_brick_computing_a_single_value_into_an_isf_s_number_is_called() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(HALF_ID, "half"), ui_node(GENERATOR_ID, "generator")],
            vec![connection(0, "main", 1, "amount")],
        ),
        shown: UiNodeIndex(1),
    };
    compile_against(&previewed, &more_brick_scenes()).unwrap();
}

/// A function input whose type no function stands in for, left unwired, is the user's to
/// wire: the error names it.
#[test]
fn an_unwired_function_input_no_function_stands_in_for_is_named() {
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(CURVE_ID, "curve")], vec![]),
        shown: UiNodeIndex(0),
    };
    let error = compile_against(&previewed, &more_brick_scenes()).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User, "{error}");
    assert!(format!("{error:?}").contains("curve"), "{error:?}");
}

/// A Brick is called like any scene: an update rate set on one steps it at that rate.
#[test]
fn a_brick_steps_at_its_own_update_rate() {
    let mut disk = ui_node(DISK_ID, "disk");
    disk.placement_mut().unwrap().update_rate = UpdateRate::Fixed {
        rate: FrequencyValue(10.0),
        max_ticks_per_frame: None,
    };
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![disk], vec![]),
        shown: UiNodeIndex(0),
    };
    compile_against(&previewed, &more_brick_scenes()).unwrap();
}

/// A shape wired into a graph scene's image Output - an image of any colour - is baked
/// drawn, as a colour: the graph placing the scene reads its colours.
#[test]
fn a_shape_into_an_image_output_reaches_the_caller_drawn() {
    let output = OutputDeclaration {
        id: SlotId::new("image").unwrap(),
        label: "image".to_owned(),
        slot_type: SlotType::RADIANCE_IMAGE,
        archetype_part: None,
    };
    let child = UiGraph::new(
        CHILD_ID,
        vec![
            ui_node(DISK_ID, "disk"),
            ui_node_of(StoredKind::Output(output), "image output"),
        ],
        vec![connection(0, "main", 1, GRAPH_UI_NODE_PIN)],
    );
    let mut scenes = more_brick_scenes();
    let child = GraphScene::new(child, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        CHILD_ID,
        "child",
        SceneHashes::of_whole_source(0),
        child,
    ));
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(CHILD_ID, "child"), ui_node(POST_ID, "post")],
            vec![wire(0, 1, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    compile_against(&previewed, &scenes).unwrap();
}

/// A graph scene whose Output a shape is wired into returns that shape as a function, which feeds
/// an input reading one as a Brick does: a user's own Disk -> Outline outlined again.
#[test]
fn a_graph_scene_returns_the_function_wired_into_its_output() {
    let output = OutputDeclaration {
        id: SlotId::new("shape").unwrap(),
        label: "shape".to_owned(),
        slot_type: SlotType::single(ValueType::SignedDistance),
        archetype_part: None,
    };
    let child = UiGraph::new(
        CHILD_ID,
        vec![
            ui_node(DISK_ID, "disk"),
            ui_node(OUTLINE_ID, "outline"),
            ui_node_of(StoredKind::Output(output), "shape output"),
        ],
        vec![
            connection(0, "main", 1, "shape"),
            connection(1, "main", 2, GRAPH_UI_NODE_PIN),
        ],
    );
    let mut scenes = brick_scenes();
    let child = GraphScene::new(child, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        CHILD_ID,
        "child",
        SceneHashes::of_whole_source(0),
        child,
    ));
    let previewed = shown_last(
        vec![ui_node(CHILD_ID, "child"), ui_node(OUTLINE_ID, "outline")],
        vec![connection(0, "shape", 1, "shape")],
    );
    compile_against(&previewed, &scenes).unwrap();
}

const NOISE_ID: SceneId = SceneId::from_raw(36);
const ROTATE_ID: SceneId = SceneId::from_raw(37);
const SINE_ID: SceneId = SceneId::from_raw(38);
const PLOT_ID: SceneId = SceneId::from_raw(39);

/// A number varying with the position.
const NOISE: &str = r#"
```json5
{
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "Number"}, role: "generator.output"}],
}
```

```wgsl
fn main(position: vec2f) -> f32 {
    return 0.3 + 0.1 * sin(position.x * 10.0);
}
```
"#;

/// A point turned about the origin.
const ROTATE: &str = r#"
```json5
{
    inputs: [
        {id: "point", type: "Position2D", role: "modifier.input", default: "coollab::Disk"},
        {id: "angle", type: "Number", default: 0.5},
    ],
    outputs: [{id: "main", type: "Position2D", role: "modifier.output"}],
}
```

```wgsl
fn main() -> vec2f {
    let c = cos(angle());
    let s = sin(angle());
    let p = point();
    return vec2f(c * p.x - s * p.y, s * p.x + c * p.y);
}
```
"#;

/// A wave of its role input.
const SINE: &str = r#"
```json5
{
    inputs: [
        {id: "x", type: "Number", default: 0.0, role: "modifier.input"},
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

/// A curve drawn: reads a function of a number.
const PLOT: &str = r#"
```json5
{
    inputs: [{id: "curve", type: {parameters: ["Number"], returns: "Number"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return p.y - curve(p.x);
}
```
"#;

/// [`more_brick_scenes`], with the Bricks lifting and passing functions.
fn lifting_scenes() -> Scenes {
    let mut scenes = more_brick_scenes();
    for (id, name, text) in [
        (NOISE_ID, "Noise", NOISE),
        (ROTATE_ID, "Rotate", ROTATE),
        (SINE_ID, "Sine", SINE),
        (PLOT_ID, "Plot", PLOT),
    ] {
        scenes.insert_keeping_compiles(brick_scene(id, name, text));
    }
    scenes
}

/// `nodes` wired by `connections`, the last shown.
pub(super) fn shown_last(nodes: Vec<UiNode>, connections: Vec<UiConnection>) -> Previewed {
    let shown = UiNodeIndex(nodes.len() - 1);
    Previewed {
        graph: UiGraph::new(GRAPH_ID, nodes, connections),
        shown,
    }
}

/// The disk computes over the noise's position, which is its own.
#[test]
fn a_noise_into_a_disks_radius_is_lifted() {
    let previewed = shown_last(
        vec![ui_node(NOISE_ID, "noise"), ui_node(DISK_ID, "disk")],
        vec![connection(0, "main", 1, "radius")],
    );
    compile_against(&previewed, &lifting_scenes()).unwrap();
}

/// Each Rotate is the disk read at the point it turns.
#[test]
fn a_disk_rotated_twice_is_a_shape() {
    let previewed = shown_last(
        vec![
            ui_node(DISK_ID, "disk"),
            ui_node(ROTATE_ID, "first"),
            ui_node(ROTATE_ID, "second"),
        ],
        vec![
            connection(0, "main", 1, "point"),
            connection(1, "main", 2, "point"),
        ],
    );
    compile_against(&previewed, &lifting_scenes()).unwrap();
}

const TRANSLATE_ID: SceneId = SceneId::from_raw(49);

/// A disk, a function of a `Position2D`, wired into the shipped Translate's point, of a
/// `Position`: the dimension bound from the disk's parameter, the disk read at the moved point.
#[test]
fn a_disk_into_a_point_following_the_dimension_is_read_by_the_domain_rule() {
    let previewed = shown_last(
        vec![ui_node(DISK_ID, "disk"), ui_node(TRANSLATE_ID, "translate")],
        vec![connection(0, "main", 1, "point")],
    );
    let mut scenes = lifting_scenes();
    scenes.insert_keeping_compiles(brick_scene(
        TRANSLATE_ID,
        "Translate",
        include_str!("../../../../../../apps/editor/res/Library/Transforms/Translate.clbbrick"),
    ));
    compile_against(&previewed, &scenes).unwrap();
}

/// The shipped Translate, its point following the dimension, places the function standing in for
/// it while nothing is wired into it, as Rotate does, and turns it.
#[test]
fn an_unwired_point_following_the_dimension_places_its_default() {
    let translate =
        include_str!("../../../../../../apps/editor/res/Library/Transforms/Translate.clbbrick");
    // Any shape does for the Checkerboard it names.
    let defaults = BTreeMap::from([("coollab::Checkerboard".parse().unwrap(), DISK_ID)]);
    let mut scenes = lifting_scenes();
    scenes.insert_keeping_compiles(
        brick_scene(TRANSLATE_ID, "Translate", translate).with_owned_entry_copies(defaults),
    );
    let placed = defaults_to_place(&scenes, TRANSLATE_ID, |_| false).unwrap();
    let placed: Vec<&str> = placed
        .iter()
        .map(|default| default.input.as_str())
        .collect();
    assert_eq!(placed, ["point"]);
    let previewed = shown_last(vec![ui_node(TRANSLATE_ID, "translate")], vec![]);
    compile_against(&previewed, &scenes).unwrap();
}

/// What a producer following the dimension declares it computes is read in the dimension of what
/// it produced: a `Position2D`'s encoding from Translate placed in 2D.
#[test]
fn a_wire_from_an_output_following_the_dimension_carries_its_encoding_in_its_dimension() {
    let translate =
        include_str!("../../../../../../apps/editor/res/Library/Transforms/Translate.clbbrick");
    let output = brick_scene(TRANSLATE_ID, "Translate", translate);
    let output = output.interface().ready().unwrap().outputs[0]
        .contract
        .clone();
    use compiler::hir_graph::GraphBuilder;
    use compiler::ir::HirConstantDyn;
    use runtime::operations::prelude::DataType;
    use scene_format::{Wire, wired_encoding};
    use slots::{Encoding, ValueType};
    let position = DataType::Slot(SlotType::single(ValueType::Position2D)).default_value();
    let mut graph = HirGraph::new();
    let producer = graph.add_dyn_node(HirConstantDyn::new(position.unwrap()));
    let input = SlotId::new("point").unwrap();
    let wired = BTreeMap::from([(
        SlotPath::of_slot(input.clone()),
        Wire::of_default(producer, Some(output)),
    )]);
    assert_eq!(
        wired_encoding(&wired, &input),
        Some(Encoding::Position2D.into())
    );
}

/// A Rotate whose point nothing is wired into turns its default, an image.
#[test]
fn an_unwired_point_places_its_default_read_by_the_domain_rule() {
    let defaults = BTreeMap::from([(DISK_ENTRY.parse().unwrap(), DISK_ID)]);
    let mut scenes = lifting_scenes();
    scenes.insert_keeping_compiles(
        brick_scene(ROTATE_ID, "Rotate", ROTATE).with_owned_entry_copies(defaults),
    );
    let previewed = shown_last(vec![ui_node(ROTATE_ID, "rotate")], vec![]);
    compile_against(&previewed, &scenes).unwrap();
}

/// A scene picked for an unwired role input is placed in place of its default: a Rotate
/// whose project holds no copy of its default turns the Disk picked for its point.
#[test]
fn a_scene_picked_for_an_unwired_role_input_replaces_its_default() {
    let unpicked = shown_last(vec![ui_node(ROTATE_ID, "rotate")], vec![]);
    assert!(compile_against(&unpicked, &lifting_scenes()).is_err());
    let rotate = nesting(
        ui_node(ROTATE_ID, "rotate"),
        "point",
        DISK_ID,
        "disk",
        "main",
    );
    let picked = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![rotate], vec![]),
        shown: UiNodeIndex(0),
    };
    compile_against(&picked, &lifting_scenes()).unwrap();
}

/// A Sine whose `x` nothing is wired into is the function of it, which the plot reads; a
/// number wired into its `x` makes it a number, which the plot refuses, naming the fix.
#[test]
fn a_brick_of_an_unwired_role_input_is_passed_as_its_function() {
    let passed = shown_last(
        vec![ui_node(SINE_ID, "sine"), ui_node(PLOT_ID, "plot")],
        vec![connection(0, "main", 1, "curve")],
    );
    compile_against(&passed, &lifting_scenes()).unwrap();
    let valued = shown_last(
        vec![
            ui_node(HALF_ID, "half"),
            ui_node(SINE_ID, "sine"),
            ui_node(PLOT_ID, "plot"),
        ],
        vec![
            connection(0, "main", 1, "x"),
            connection(1, "main", 2, "curve"),
        ],
    );
    let error = compile_against(&valued, &lifting_scenes()).unwrap_err();
    assert!(error.fixes().join(" ").contains("unplug 'x'"), "{error:?}");
}

/// A Sine passed as the function of its `x` keeps what is wired into its other inputs: a number
/// wired into its amplitude is captured with the function the plot reads.
#[test]
fn a_scene_passed_as_a_function_keeps_the_wires_into_its_other_inputs() {
    let passed = shown_last(
        vec![
            ui_node(HALF_ID, "half"),
            ui_node(SINE_ID, "sine"),
            ui_node(PLOT_ID, "plot"),
        ],
        vec![
            connection(0, "main", 1, "amplitude"),
            connection(1, "main", 2, "curve"),
        ],
    );
    let executable = compile_against(&passed, &lifting_scenes()).unwrap();
    let read = unwired_inputs_read(&executable);
    assert!(
        !read.iter().any(|(_, input)| input == "amplitude"),
        "the wire into the amplitude is read, not its value: {read:?}"
    );
}

/// A Sine wired into the built-in Plot is drawn as its curve, and into Color Plot as the colours
/// along it: each reads it as the function of its `x`.
#[test]
fn a_sine_wired_into_a_plot_or_a_color_plot_compiles_as_its_curve() {
    const DRAWING_ID: SceneId = SceneId::from_raw(43);
    for built_in in ["view.plot", "view.color_plot"] {
        let mut scenes = lifting_scenes();
        scenes.insert_keeping_compiles(Scene::from_source(
            DRAWING_ID,
            built_in,
            SceneHashes::of_whole_source(0),
            crate::BuiltInSource {
                id: built_in.to_owned(),
            },
        ));
        let drawn = shown_last(
            vec![ui_node(SINE_ID, "sine"), ui_node(DRAWING_ID, "drawing")],
            vec![connection(0, "main", 1, "function")],
        );
        compile_against(&drawn, &scenes).unwrap_or_else(|error| panic!("{built_in}: {error:?}"));
    }
}

const BANDS_ID: SceneId = SceneId::from_raw(42);

/// A disk whose distance is reshaped: reads a function of a distance.
const BANDS: &str = r#"
```json5
{
    inputs: [{id: "profile", type: {parameters: ["SignedDistance"], returns: "SignedDistance"}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return profile(length(p) - 0.5);
}
```
"#;

/// An Outline whose shape nothing is wired into is passed as the function of it where one is
/// read, though its shape defaults to a Disk: the default is only for what reads its value,
/// which still outlines the Disk.
#[test]
fn passing_a_brick_as_a_function_wins_over_its_picker_default() {
    let defaults = BTreeMap::from([(DISK_ENTRY.parse().unwrap(), DISK_ID)]);
    let mut scenes = lifting_scenes();
    scenes.insert_keeping_compiles(
        brick_scene(OUTLINE_ID, "Outline", OUTLINE).with_owned_entry_copies(defaults),
    );
    scenes.insert_keeping_compiles(brick_scene(BANDS_ID, "Bands", BANDS));
    let passed = shown_last(
        vec![ui_node(OUTLINE_ID, "outline"), ui_node(BANDS_ID, "bands")],
        vec![connection(0, "main", 1, "profile")],
    );
    compile_against(&passed, &scenes).unwrap();
    let outlined = shown_last(vec![ui_node(OUTLINE_ID, "outline")], vec![]);
    compile_against(&outlined, &scenes).unwrap();
}

/// Outline and Bands, the Outline's shape defaulting to a Disk.
fn outline_scenes() -> Scenes {
    let defaults = BTreeMap::from([(DISK_ENTRY.parse().unwrap(), DISK_ID)]);
    let mut scenes = lifting_scenes();
    scenes.insert_keeping_compiles(
        brick_scene(OUTLINE_ID, "Outline", OUTLINE).with_owned_entry_copies(defaults),
    );
    scenes.insert_keeping_compiles(brick_scene(BANDS_ID, "Bands", BANDS));
    scenes
}

/// A scene picked for an Outline's shape is no wire of the user's: a wire reading the Outline as
/// a function of its shape takes it as its argument, ignoring the pick.
#[test]
fn a_brick_whose_role_input_is_picked_is_still_passed_as_a_function() {
    let outline = nesting(
        ui_node(OUTLINE_ID, "outline"),
        "shape",
        DISK_ID,
        "picked",
        "main",
    );
    let passed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![outline, ui_node(BANDS_ID, "bands")],
            vec![connection(0, "main", 1, "profile")],
        ),
        shown: UiNodeIndex(1),
    };
    compile_against(&passed, &outline_scenes()).unwrap();
}

/// Previewed alone, an Outline shows the Disk its shape defaults to, outlined - a shape - not the
/// function of its shape: what fills its role inputs is what its value reads.
#[test]
fn a_brick_whose_role_input_is_filled_previewed_is_its_value() {
    let previewed = shown_last(vec![ui_node(OUTLINE_ID, "outline")], vec![]);
    let scenes = outline_scenes();
    let (graph, _) = build_preview(&previewed, &scenes).unwrap();
    let PinType::ValueFunction(shown) = &graph.output_pin_specs()[0].pin_type else {
        panic!("the Outline previewed is shown as no shape");
    };
    assert!(
        shown.form.is_function_of(ValueType::Position2D),
        "{shown:?}"
    );
    compile_against(&previewed, &scenes).unwrap();
}

/// Previewed alone, a Brick shows its value, whatever a reader of a function could pass it as: a
/// Sine shows its value at its `x`, a Plot showing its wave.
#[test]
fn a_brick_previewed_alone_shows_its_value() {
    let previewed = shown_last(vec![ui_node(SINE_ID, "sine")], vec![]);
    let scenes = lifting_scenes();
    let (graph, _) = build_preview(&previewed, &scenes).unwrap();
    let shown = &graph.output_pin_specs()[0].pin_type;
    let is_a_function =
        matches!(shown, PinType::ValueFunction(function) if function.form != Form::Value);
    assert!(!is_a_function, "the Sine previewed is shown as {shown:?}");
    compile_against(&previewed, &scenes).unwrap();
}

/// An unwired role input of a number keeps its value: read from the value store.
#[test]
fn an_unwired_role_input_of_a_number_is_a_value() {
    let sine = ui_node(SINE_ID, "sine");
    let previewed = shown_last(
        vec![sine.clone(), ui_node(DISK_ID, "disk")],
        vec![connection(0, "main", 1, "radius")],
    );
    let executable = compile_against(&previewed, &lifting_scenes()).unwrap();
    let mut read = unwired_inputs_read(&executable);
    read.sort();
    assert_eq!(
        read,
        [
            (sine.id().as_authored(), "amplitude".to_owned()),
            (sine.id().as_authored(), "x".to_owned())
        ]
    );
}

const SPOT_ID: SceneId = SceneId::from_raw(40);
const ROUND_ID: SceneId = SceneId::from_raw(41);

/// A disk whose radius is a `Percentage`: a number wired into it is read as a percentage of
/// a range, a step of its own.
const SPOT: &str = r#"
```json5
{
    inputs: [{id: "size", type: "Percentage", default: 0.5}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - size();
}
```
"#;

/// A disk whose radius is a `Length`: a number wired into it is read as one, a step of its own.
const ROUND: &str = r#"
```json5
{
    inputs: [{id: "radius", type: "Length", default: 0.5}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - radius();
}
```
"#;

/// [`lifting_scenes`], with [`SPOT`] and [`ROUND`].
fn disk_scenes() -> Scenes {
    let mut scenes = lifting_scenes();
    for (id, name, text) in [(SPOT_ID, "Spot", SPOT), (ROUND_ID, "Round", ROUND)] {
        scenes.insert_keeping_compiles(brick_scene(id, name, text));
    }
    scenes
}

/// A number a function computes - a constant, a noise lifted, a Sine of the time - read as a
/// percentage of a range or as a length is converted in the shader reading it, never as data,
/// which holds no ValueFunction.
#[test]
fn a_number_function_read_as_another_type_is_converted_in_its_shader() {
    for (producer, input, consumer) in [
        (HALF_ID, "size", SPOT_ID),
        (NOISE_ID, "size", SPOT_ID),
        (HALF_ID, "radius", ROUND_ID),
        (NOISE_ID, "radius", ROUND_ID),
        (SINE_ID, "radius", ROUND_ID),
    ] {
        let previewed = shown_last(
            vec![ui_node(producer, "number"), ui_node(consumer, "disk")],
            vec![connection(0, "main", 1, input)],
        );
        let compiled = compile_against(&previewed, &disk_scenes());
        assert!(compiled.is_ok(), "into '{input}': {:?}", compiled.err());
    }
}

/// A shape into a number (Sine's `x`, `amplitude`) or a length (Round's `radius`) is drawn into
/// its coverage, the Brick reading it lifted over its position.
#[test]
fn a_shape_into_a_number_or_a_length_is_drawn() {
    for (input, consumer, label) in [
        ("x", SINE_ID, "sine"),
        ("amplitude", SINE_ID, "sine"),
        ("radius", ROUND_ID, "round"),
    ] {
        let previewed = shown_last(
            vec![ui_node(DISK_ID, "disk"), ui_node(consumer, label)],
            vec![connection(0, "main", 1, input)],
        );
        let compiled = compile_against(&previewed, &disk_scenes());
        assert!(compiled.is_ok(), "into '{input}': {:?}", compiled.err());
    }
}

const KEYED_DISK_ID: SceneId = SceneId::from_raw(32);
const RING_ID: SceneId = SceneId::from_raw(33);

/// A Disk of the radius of its first key.
const KEYED_DISK: &str = r#"
```json5
{
    inputs: [{id: "keys", type: "KeyframeTable<Number>", default: [{position: 0, value: 0.5}]}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - keys_value(0u);
}
```
"#;

/// An Outline whose shape defaults to a keyed Disk of two keys.
const RING: &str = r#"
```json5
{
    inputs: [
        {
            id: "shape",
            type: "SignedDistance",
            role: "modifier.input",
            default: {function: "coollab::KeyedDisk", inputs: {keys: [{position: 0, value: 0.25}, {position: 1, value: 1}]}},
        },
    ],
    outputs: [{id: "main", type: "SignedDistance", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 {
    return abs(shape()) - 0.05;
}
```
"#;

/// The reads of a table in `executable`, in any of its functions.
fn table_reads(executable: &Executable) -> Vec<&OpReadTable> {
    (executable.functions())
        .flat_map(|(_, function)| function.code.operations.iter())
        .filter_map(|operation| match operation {
            Operation::ReadTable(read) => Some(read),
            _ => None,
        })
        .collect()
}

/// An unwired Table input reads the table its UiNode holds of it from the tables store, so editing
/// a key recompiles nothing.
#[test]
fn an_unwired_table_input_reads_the_table_its_ui_node_holds() {
    let keyed = ui_node(KEYED_DISK_ID, "keyed disk");
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![keyed.clone()], vec![]),
        shown: UiNodeIndex(0),
    };
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(KEYED_DISK_ID, "Keyed Disk", KEYED_DISK));
    let executable = compile_against(&previewed, &scenes).unwrap();
    let keys = SlotPath::of_slot(SlotId::new("keys").unwrap());
    let reads = table_reads(&executable);
    assert_eq!(reads.len(), 1);
    let TableCellsSource::Stored { table } = &reads[0].source else {
        panic!("a constant table read");
    };
    assert_eq!(
        *table,
        TableId::of_unwired_input(GRAPH_ID, keyed.id().as_authored(), &keys)
    );
}

/// A default function is a UiNode its holder owns, declaring the rows its holder sets on its
/// Table input, which it reads from the table it holds, as any UiNode does.
#[test]
fn a_default_function_reads_the_rows_its_holder_sets() {
    let ring = ui_node(RING_ID, "ring");
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ring], vec![]),
        shown: UiNodeIndex(0),
    };
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(KEYED_DISK_ID, "Keyed Disk", KEYED_DISK));
    let defaults = BTreeMap::from([("coollab::KeyedDisk".parse().unwrap(), KEYED_DISK_ID)]);
    scenes.insert_keeping_compiles(
        brick_scene(RING_ID, "Ring", RING).with_owned_entry_copies(defaults.clone()),
    );
    let keys = SlotId::new("keys").unwrap();
    let mut owning = previewed.graph.clone();
    place_owned_defaults(&mut owning, &scenes, None).unwrap();
    let keyed = &owning.nodes[0].placement().unwrap().nested[&SlotId::new("shape").unwrap()];
    let keyed = &keyed.placement;
    let declared = (keyed.values_set_by_owner)
        .get(&keys)
        .and_then(|rows| rows.as_array());
    assert_eq!(declared.map(Vec::len), Some(2));
    let executable = compile_against(&previewed, &scenes).unwrap();
    let reads = table_reads(&executable);
    assert_eq!(reads.len(), 1);
    let TableCellsSource::Stored { table } = &reads[0].source else {
        panic!("a constant table read");
    };
    let held =
        TableId::of_unwired_input(GRAPH_ID, keyed.id.as_authored(), &SlotPath::of_slot(keys));
    assert_eq!(*table, held);

    let setting_no_input = RING.replace("inputs: {keys", "inputs: {knots");
    scenes.insert_keeping_compiles(
        brick_scene(RING_ID, "Ring", &setting_no_input).with_owned_entry_copies(defaults),
    );
    assert!(compile_against(&previewed, &scenes).is_err());
}

const KEYED_CURVE_ID: SceneId = SceneId::from_raw(43);
const SIZED_ID: SceneId = SceneId::from_raw(44);
const MIX_ID: SceneId = SceneId::from_raw(45);

/// A number shaped by keys along `t`: its first key's value, scaled by `t`.
const KEYED_CURVE: &str = r#"
```json5
{
    inputs: [
        {id: "t", type: "Number", default: 0, role: "modifier.input"},
        {id: "keys", type: "KeyframeTable<Number>", default: [{position: 0, value: 1}]},
    ],
    outputs: [{id: "main", type: "Number", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 {
    return keys_value(0u) * t();
}
```
"#;

/// A disk whose radius is a function of a percentage, read halfway, defaulting to a keyed curve.
const SIZED: &str = r#"
```json5
{
    inputs: [
        {
            id: "size",
            type: {parameters: ["Percentage"], returns: "Number"},
            default: {function: "coollab::KeyedCurve", inputs: {keys: [{position: 0, value: 0.5}, {position: 1, value: 0}]}},
        },
    ],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - size(0.5);
}
```
"#;

/// A function input whose default is a Brick of a role input is passed that Brick as the function
/// of its role input - a Keyframes as a function of the age - its keys the table the UiNode
/// placing it holds.
#[test]
fn a_role_input_default_is_passed_as_the_function_of_its_role_input() {
    let previewed = shown_last(vec![ui_node(SIZED_ID, "sized")], vec![]);
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(KEYED_CURVE_ID, "Keyed Curve", KEYED_CURVE));
    let defaults = BTreeMap::from([("coollab::KeyedCurve".parse().unwrap(), KEYED_CURVE_ID)]);
    scenes.insert_keeping_compiles(
        brick_scene(SIZED_ID, "Sized", SIZED).with_owned_entry_copies(defaults),
    );
    let executable = compile_against(&previewed, &scenes).unwrap();
    let reads = table_reads(&executable);
    assert!(!reads.is_empty());
    let curve = owned_id(
        Producer::UiNode(previewed.graph.nodes[0].id()),
        &SlotId::new("size").unwrap(),
        KEYED_CURVE_ID,
    );
    let keys = SlotPath::of_slot(SlotId::new("keys").unwrap());
    let held = TableId::of_unwired_input(GRAPH_ID, curve.as_authored(), &keys);
    for read in reads {
        assert!(matches!(&read.source, TableCellsSource::Stored { table } if *table == held));
    }
}

const FADED_ID: SceneId = SceneId::from_raw(46);

/// A disk whose radius is an opacity of a percentage, read halfway, defaulting to a keyed curve
/// computing a number - as Opacity over Life defaults to a Keyframes.
const FADED: &str = r#"
```json5
{
    inputs: [
        {
            id: "fade",
            type: {parameters: ["Percentage"], returns: "Opacity"},
            default: {function: "coollab::KeyedCurve", inputs: {keys: [{position: 0, value: 1}, {position: 1, value: 0}]}},
        },
    ],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - fade(0.5);
}
```
"#;

/// A default function computing another ValueType than its input's function - a curve of numbers
/// into a function computing an opacity - is converted value by value where its reader calls it.
#[test]
fn a_default_function_of_another_value_type_is_converted() {
    let previewed = shown_last(vec![ui_node(FADED_ID, "faded")], vec![]);
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(KEYED_CURVE_ID, "Keyed Curve", KEYED_CURVE));
    let defaults = BTreeMap::from([("coollab::KeyedCurve".parse().unwrap(), KEYED_CURVE_ID)]);
    scenes.insert_keeping_compiles(
        brick_scene(FADED_ID, "Faded", FADED).with_owned_entry_copies(defaults),
    );
    compile_against(&previewed, &scenes).unwrap();
}

/// A value set on an input of a default function that nothing plugs - its role input, the
/// function's parameter - is an error, not silently dropped.
#[test]
fn a_value_set_on_an_input_nothing_plugs_is_an_error() {
    let previewed = shown_last(vec![ui_node(SIZED_ID, "sized")], vec![]);
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(KEYED_CURVE_ID, "Keyed Curve", KEYED_CURVE));
    let defaults = BTreeMap::from([("coollab::KeyedCurve".parse().unwrap(), KEYED_CURVE_ID)]);
    let setting_the_role_input = SIZED.replace("inputs: {keys", "inputs: {t: 0.3, keys");
    scenes.insert_keeping_compiles(
        brick_scene(SIZED_ID, "Sized", &setting_the_role_input).with_owned_entry_copies(defaults),
    );
    assert!(compile_against(&previewed, &scenes).is_err());
}

const MIX_COLORS_ID: SceneId = SceneId::from_raw(46);

/// Two Radiances wired into Mix Colors are each tonemapped on their wire, then mixed as colours.
#[test]
fn radiances_into_mix_colors_are_tonemapped_then_mixed() {
    let radiance = ValueDeclaration {
        label: "radiance".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Radiance).with_alpha()),
        editing_spec: EditingSpec::default(),
    };
    let previewed = shown_last(
        vec![
            ui_node_of(StoredKind::Value(radiance.clone()), "a"),
            ui_node_of(StoredKind::Value(radiance), "b"),
            ui_node(MIX_COLORS_ID, "mix colors"),
        ],
        vec![
            connection(0, GRAPH_UI_NODE_PIN, 2, "a"),
            connection(1, GRAPH_UI_NODE_PIN, 2, "b"),
        ],
    );
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(
        MIX_COLORS_ID,
        "Mix Colors",
        include_str!("../../../../../../apps/editor/res/Library/Images/Mix Colors.clbbrick"),
    ));
    let executable = compile_against(&previewed, &scenes).unwrap();
    let tonemapped = (executable.entry_function().code.operations.iter())
        .filter(|operation| {
            matches!(
                operation,
                Operation::Convert(convert)
                    if convert.conversion.radiance_to_color() == Some(RadianceToColor::Tonemap)
            )
        })
        .count();
    assert_eq!(tonemapped, 2);
}

/// `a` and `b` mixed by `t`, of any Interpolable `T`.
const MIX: &str = r#"
```json5
{
    generics: {T: "Interpolable"},
    inputs: [
        {id: "a", type: "T"},
        {id: "b", type: "T"},
        {id: "t", type: "Percentage", default: 0.5},
    ],
    outputs: [{id: "main", type: "T", role: "generator.output"}],
}
```

```wgsl
fn main() -> T {
    return a() + (b() - a()) * t();
}
```
"#;

/// Colours wired into a generic Mix are refused: a colour mixes in a space chosen for it, which
/// Mix Colors takes.
#[test]
fn colours_into_a_generic_mix_are_refused() {
    let colour = ValueDeclaration {
        label: "colour".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Color).with_alpha()),
        editing_spec: EditingSpec::default(),
    };
    let previewed = shown_last(
        vec![
            ui_node_of(StoredKind::Value(colour.clone()), "a"),
            ui_node_of(StoredKind::Value(colour), "b"),
            ui_node(MIX_ID, "mix"),
        ],
        vec![
            connection(0, GRAPH_UI_NODE_PIN, 2, "a"),
            connection(1, GRAPH_UI_NODE_PIN, 2, "b"),
        ],
    );
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(MIX_ID, "Mix", MIX));
    assert!(compile_against(&previewed, &scenes).is_err());
}

const ADD_ID: SceneId = SceneId::from_raw(78);

/// A Time Point wired into the shipped Add, whose bound admits no Time Point, is read as a number
/// of seconds on its wire.
#[test]
fn a_time_point_into_a_generic_add_is_read_as_a_number() {
    let time = ValueDeclaration {
        label: "time".to_owned(),
        slot_type: SlotType::single(ValueType::TimePoint),
        editing_spec: EditingSpec::default(),
    };
    let previewed = shown_last(
        vec![
            ui_node_of(StoredKind::Value(time), "time"),
            ui_node(ADD_ID, "add"),
        ],
        vec![connection(0, GRAPH_UI_NODE_PIN, 1, "a")],
    );
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(
        ADD_ID,
        "Add",
        include_str!("../../../../../../apps/editor/res/Library/Math/Add.clbbrick"),
    ));
    let executable = compile_against(&previewed, &scenes).unwrap();
    assert!(
        (executable.entry_function().code.operations.iter()).any(|operation| matches!(
            operation,
            Operation::Convert(convert) if matches!(
                (convert.conversion.value.value_type_step.as_ref()).and_then(|step| step.route()),
                Some(Route { read_out: ReadOut::InTimeUnit(_), .. })
            )
        ))
    );
}

const SMOOTH_ID: SceneId = SceneId::from_raw(46);
const DOUBLE_ID: SceneId = SceneId::from_raw(47);

/// A number smoothed into 0..1.
const SMOOTH: &str = r#"
```json5
{
    inputs: [{id: "value", type: "Number", default: 0.0, role: "modifier.input"}],
    outputs: [{id: "main", type: "Number", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 {
    return smoothstep(-0.2, 0.2, value());
}
```
"#;

/// The Input UiNode of a graph of a number, `id`.
fn number_input(id: &str) -> UiNode {
    let input = crate::InputDeclaration {
        id: SlotId::new(id).unwrap(),
        label: id.to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    };
    ui_node_of(StoredKind::Input(input), id)
}

/// The Output UiNode of a graph of a number, `y`.
fn number_output() -> UiNode {
    let output = OutputDeclaration {
        id: SlotId::new("y").unwrap(),
        label: "y".to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        archetype_part: None,
    };
    ui_node_of(StoredKind::Output(output), "y")
}

/// [`lifting_scenes`], with Smooth, Double x, and the graph of `child` wired by `connections` as
/// the scene [`CHILD_ID`].
fn with_child(child: Vec<UiNode>, connections: Vec<UiConnection>) -> Scenes {
    let mut scenes = lifting_scenes();
    scenes.insert_keeping_compiles(brick_scene(SMOOTH_ID, "Smooth", SMOOTH));
    scenes.insert_keeping_compiles(Scene::from_source(
        DOUBLE_ID,
        "Double x",
        SceneHashes::of_whole_source(0),
        crate::BuiltInSource {
            id: "test.double_x".to_owned(),
        },
    ));
    let child = UiGraph::new(CHILD_ID, child, connections);
    let child = GraphScene::new(child, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        CHILD_ID,
        "child",
        SceneHashes::of_whole_source(0),
        child,
    ));
    scenes
}

/// Whether the input `id` of the scene [`CHILD_ID`] can take an argument.
fn child_input_as_argument(scenes: &Scenes, id: &str) -> ArgumentUse {
    let interface = scenes
        .get(CHILD_ID)
        .unwrap()
        .interface()
        .ready_or_error()
        .unwrap();
    interface.input(id).unwrap().argument_use()
}

/// A graph scene of Bricks - its Input into a Sine, smoothed - is passed into a Plot as the
/// function of its Input, which its interface says can take an argument: the Sine and the Smooth
/// lift its identity.
#[test]
fn a_graph_scene_of_bricks_is_passed_as_the_function_of_its_input() {
    let scenes = with_child(
        vec![
            number_input("x"),
            ui_node(SINE_ID, "sine"),
            ui_node(SMOOTH_ID, "smooth"),
            number_output(),
        ],
        vec![
            connection(0, GRAPH_UI_NODE_PIN, 1, "x"),
            connection(1, "main", 2, "value"),
            connection(2, "main", 3, GRAPH_UI_NODE_PIN),
        ],
    );
    assert_eq!(child_input_as_argument(&scenes, "x"), ArgumentUse::Argument);
    let plotted = shown_last(
        vec![ui_node(CHILD_ID, "child"), ui_node(PLOT_ID, "plot")],
        vec![connection(0, "y", 1, "curve")],
    );
    assert!(places_as_function_of(&plotted, &scenes, "x"));
    compile_against(&plotted, &scenes).unwrap();
}

const FIELD_ID: SceneId = SceneId::from_raw(48);

/// A field drawn: reads a function of two numbers.
const FIELD: &str = r#"
```json5
{
    inputs: [{
        id: "field",
        type: {parameters: ["Number", "Number"], returns: "Number"},
    }],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return field(p.x, p.y);
}
```
"#;

/// A graph scene of two Inputs, a Sine's `x` and amplitude, is passed into a field as the function
/// of both, each its own parameter: the identity of each a function of both, lifted through the
/// Sine, never merged into one.
#[test]
fn a_graph_scene_is_passed_as_a_function_of_two_arguments() {
    let mut scenes = with_child(
        vec![
            number_input("x"),
            number_input("amplitude"),
            ui_node(SINE_ID, "sine"),
            number_output(),
        ],
        vec![
            connection(0, GRAPH_UI_NODE_PIN, 2, "x"),
            connection(1, GRAPH_UI_NODE_PIN, 2, "amplitude"),
            connection(2, "main", 3, GRAPH_UI_NODE_PIN),
        ],
    );
    scenes.insert_keeping_compiles(brick_scene(FIELD_ID, "Field", FIELD));
    let drawn = shown_last(
        vec![ui_node(CHILD_ID, "child"), ui_node(FIELD_ID, "field")],
        vec![connection(0, "y", 1, "field")],
    );
    assert!(places_as_function_of(&drawn, &scenes, "x"));
    assert!(places_as_function_of(&drawn, &scenes, "amplitude"));
    compile_against(&drawn, &scenes).unwrap();
}

/// Whether `previewed` places the UiNode "child" as the function of its input `argument`: a call
/// with no pin of it, which its reader passes.
fn places_as_function_of(previewed: &Previewed, scenes: &Scenes, argument: &str) -> bool {
    use compiler::ir::HirCall;
    let (graph, _) = build_preview(previewed, scenes).unwrap();
    (graph.nodes().iter())
        .filter_map(|node| node.as_any().downcast_ref::<HirCall>())
        .filter(|call| call.label == "child")
        .any(|call| !(call.arguments().iter()).any(|pin| pin.name == argument))
}

/// A graph scene whose Input is read as data on its way to the Output - doubled once, before any
/// point is - cannot take an argument: the wire passing it as a function is refused, naming the
/// UiNode in the way.
#[test]
fn a_graph_scene_input_read_as_data_is_refused_at_the_wire_naming_its_reader() {
    let scenes = with_child(
        vec![
            number_input("x"),
            ui_node(DOUBLE_ID, "double"),
            ui_node(SINE_ID, "sine"),
            number_output(),
        ],
        vec![
            connection(0, GRAPH_UI_NODE_PIN, 1, "x"),
            connection(1, "twice", 2, "x"),
            connection(2, "main", 3, GRAPH_UI_NODE_PIN),
        ],
    );
    let by = Some("double".to_owned());
    let read_as_data = ArgumentUse::Refused(NotAnArgument::ReadAsData { by });
    assert_eq!(child_input_as_argument(&scenes, "x"), read_as_data);
    let plotted = shown_last(
        vec![ui_node(CHILD_ID, "child"), ui_node(PLOT_ID, "plot")],
        vec![connection(0, "y", 1, "curve")],
    );
    let error = build_preview(&plotted, &scenes).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User, "{error:?}");
}

/// A graph scene passed as the function of its `t` keeps the wire into its other input: a number
/// wired into its volume, the Sine's amplitude, is captured with the function the Plot reads, never
/// read unwired. Its Inputs are ordered by label, `t` first: the one a Plot's parameter takes.
#[test]
fn a_graph_scene_passed_as_a_function_keeps_the_wires_into_its_other_inputs() {
    let scenes = with_child(
        vec![
            number_input("t"),
            number_input("volume"),
            ui_node(SINE_ID, "sine"),
            number_output(),
        ],
        vec![
            connection(0, GRAPH_UI_NODE_PIN, 2, "x"),
            connection(1, GRAPH_UI_NODE_PIN, 2, "amplitude"),
            connection(2, "main", 3, GRAPH_UI_NODE_PIN),
        ],
    );
    let number = ValueDeclaration {
        label: "number".to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
    };
    let plotted = shown_last(
        vec![
            ui_node_of(StoredKind::Value(number), "number"),
            ui_node(CHILD_ID, "child"),
            ui_node(PLOT_ID, "plot"),
        ],
        vec![
            connection(0, GRAPH_UI_NODE_PIN, 1, "volume"),
            connection(1, "y", 2, "curve"),
        ],
    );
    assert!(places_as_function_of(&plotted, &scenes, "t"));
    let executable = compile_against(&plotted, &scenes).unwrap();
    let read = unwired_inputs_read(&executable);
    assert!(
        !read.iter().any(|(_, input)| input == "volume"),
        "the wire into the volume is read, not its value: {read:?}"
    );
}

const WIDENED_ID: SceneId = SceneId::from_raw(50);

/// Its role input times a width.
const WIDENED: &str = r#"
```json5
{
    inputs: [
        {id: "x", type: "Number", default: 0.0, role: "modifier.input"},
        {id: "size", type: "Size2D", default: [1, 1]},
    ],
    outputs: [{id: "main", type: "Number", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 {
    return x() * size().x;
}
```
"#;

/// The scene [`CHILD_ID`] of a number, `y`: its Input `x` times the width of the render size it
/// reads, which it has no image output of its own to render at.
fn widened_by_the_render_size() -> Scenes {
    let render_size = crate::InheritedInputDeclaration {
        role: InheritedRole::render_size(),
    };
    let child = UiGraph::new(
        CHILD_ID,
        vec![
            number_input("x"),
            ui_node_of(StoredKind::InheritedInput(render_size), "render size"),
            ui_node(WIDENED_ID, "widened"),
            number_output(),
        ],
        vec![
            connection(0, GRAPH_UI_NODE_PIN, 2, "x"),
            connection(1, GRAPH_UI_NODE_PIN, 2, "size"),
            connection(2, "main", 3, GRAPH_UI_NODE_PIN),
        ],
    );
    let mut scenes = lifting_scenes();
    scenes.insert_keeping_compiles(brick_scene(WIDENED_ID, "Widened", WIDENED));
    let child = GraphScene::new(child, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        CHILD_ID,
        "child",
        SceneHashes::of_whole_source(0),
        child,
    ));
    scenes
}

/// A scene with no image output reading the render size reads its caller's: it is placed, and
/// compiles.
#[test]
fn a_scene_of_a_number_reading_the_render_size_is_placed() {
    let scenes = widened_by_the_render_size();
    let interface = scenes.interface(CHILD_ID).unwrap();
    let render_size = Some(slots::Role::Inherited(InheritedRole::render_size()));
    assert!(
        (interface.inputs.iter()).any(|input| input.contract.role == render_size),
        "{interface:?}"
    );
    let previewed = shown_last(vec![ui_node(CHILD_ID, "child")], vec![]);
    compile_against(&previewed, &scenes).unwrap();
}

/// A placement read as a function, at a resolution scale, renders at that fraction of its host's
/// render size, as its value would: its call's render size is no longer the graph's own.
#[test]
fn a_placement_read_as_a_function_renders_at_its_resolution_scale() {
    use compiler::ir::HirCall;
    let scenes = widened_by_the_render_size();
    let reads_the_graph_s_render_size = |scale: f64| {
        let mut child = ui_node(CHILD_ID, "child");
        child.placement_mut().unwrap().quality.resolution_scale =
            ResolutionScale::new(scale).unwrap();
        let plotted = shown_last(
            vec![child, ui_node(PLOT_ID, "plot")],
            vec![connection(0, "y", 1, "curve")],
        );
        assert!(places_as_function_of(&plotted, &scenes, "x"));
        let (mut graph, _) = build_preview(&plotted, &scenes).unwrap();
        let graph_s = graph.render_size().address;
        let function = (graph.nodes().iter())
            .filter_map(|node| node.as_any().downcast_ref::<HirCall>())
            .find(|call| {
                call.label == "child" && !(call.arguments().iter()).any(|pin| pin.name == "x")
            })
            .unwrap();
        let render_size = (function.arguments().iter())
            .find(|pin| {
                (pin.role.as_ref().and_then(slots::Role::inherited))
                    .is_some_and(|role| matches!(role, InheritedRole::RenderSize { .. }))
            })
            .unwrap();
        render_size.from == Some(graph_s)
    };
    assert!(reads_the_graph_s_render_size(1.));
    assert!(!reads_the_graph_s_render_size(0.5));
}

const CHECKERBOARD_ID: SceneId = SceneId::from_raw(60);
const RADIAL_GRADIENT_ID: SceneId = SceneId::from_raw(61);
const TRANSITION_ID: SceneId = SceneId::from_raw(62);

/// The shipped Checkerboard and Radial Gradient, and what a transition's two images default to
/// resolving to them.
fn transition_defaults() -> (Scenes, BTreeMap<LibraryEntryId, SceneId>) {
    let mut scenes = scenes();
    for (id, name, text) in [
        (
            CHECKERBOARD_ID,
            "Checkerboard",
            include_str!("../../../../../../apps/editor/res/Library/Images/Checkerboard.clbbrick"),
        ),
        (
            RADIAL_GRADIENT_ID,
            "Radial Gradient",
            include_str!(
                "../../../../../../apps/editor/res/Library/Images/Radial Gradient.clbbrick"
            ),
        ),
    ] {
        scenes.insert_keeping_compiles(brick_scene(id, name, text));
    }
    let resolved = BTreeMap::from([
        ("coollab::Checkerboard".parse().unwrap(), CHECKERBOARD_ID),
        (
            "coollab::Radial Gradient".parse().unwrap(),
            RADIAL_GRADIENT_ID,
        ),
    ]);
    (scenes, resolved)
}

/// A graph made from the Image transition template, its From wired into its Output, its default
/// functions resolving as `resolved` says.
fn transition_graph(resolved: &BTreeMap<LibraryEntryId, SceneId>) -> UiGraph {
    let ui_nodes: Vec<UiNode> = (crate::GraphTemplate::ImageTransition.ui_nodes().into_iter())
        .map(|kind: UiNodeKind| {
            let label = kind.archetype_part().map_or("?", |part| part.label());
            ui_node_of(kind.to_stored(), label)
        })
        .collect();
    let part_at = |part: ArchetypePart| {
        (ui_nodes.iter())
            .position(|node| node.kind.archetype_part() == Some(part))
            .unwrap()
    };
    let from = part_at(ArchetypePart::TransitionFrom);
    let output = part_at(ArchetypePart::TransitionOutput);
    let wire = connection(from, GRAPH_UI_NODE_PIN, output, GRAPH_UI_NODE_PIN);
    UiGraph {
        owned_entry_copies: resolved.clone(),
        ..UiGraph::new(TRANSITION_ID, ui_nodes, vec![wire])
    }
}

/// A graph Transition placed with its From and To unwired places the two images standing in for
/// them, as a Brick transition's do: a Checkerboard and a Radial Gradient.
#[test]
fn a_graph_transition_placed_unwired_places_a_checkerboard_and_a_radial_gradient() {
    let (mut scenes, resolved) = transition_defaults();
    let transition = GraphScene::new(transition_graph(&resolved), scenes.clone());
    let transition = Scene::from_source(
        TRANSITION_ID,
        "transition",
        SceneHashes::of_whole_source(0),
        transition,
    );
    scenes.insert_keeping_compiles(transition.with_owned_entry_copies(resolved));
    let placed = defaults_to_place(&scenes, TRANSITION_ID, |_| false).unwrap();
    let placed: BTreeMap<&str, SceneId> = (placed.iter())
        .map(|default| (default.input.as_str(), default.scene))
        .collect();
    assert_eq!(
        placed,
        BTreeMap::from([("from", CHECKERBOARD_ID), ("to", RADIAL_GRADIENT_ID)])
    );
    let previewed = shown_last(vec![ui_node(TRANSITION_ID, "transition")], vec![]);
    compile_against(&previewed, &scenes).unwrap();
}

/// A graph Transition shown on its own: each image Input owns the function its input places, so
/// its From reads a Checkerboard and its To a Radial Gradient, never transparent.
#[test]
fn a_graph_transition_s_image_inputs_shown_alone_read_their_stand_ins() {
    let (scenes, resolved) = transition_defaults();
    let mut graph = transition_graph(&resolved);
    place_owned_defaults(&mut graph, &scenes, None).unwrap();
    let owned: BTreeMap<String, SceneId> = (graph.nodes.iter())
        .filter_map(|node| {
            let function = node.nested().get(&default_function_input())?;
            let part = node.kind().archetype_part()?.label().to_owned();
            Some((part, function.placement.scene_id()))
        })
        .collect();
    assert_eq!(
        owned,
        BTreeMap::from([
            ("Transition: From".to_owned(), CHECKERBOARD_ID),
            ("Transition: To".to_owned(), RADIAL_GRADIENT_ID),
        ])
    );
    let output = (graph.nodes.iter())
        .position(|node| matches!(node.kind, UiNodeKind::Output(_)))
        .unwrap();
    let previewed = Previewed {
        graph,
        shown: UiNodeIndex(output),
    };
    compile_against(&previewed, &scenes).unwrap();
}

/// An Input UiNode whose defaults cannot be planned, of a Bundle, is the plan's error alone: the
/// image Inputs beside it still own their stand-ins.
#[test]
fn an_input_of_a_bundle_fails_alone_its_neighbours_planned() {
    let (scenes, resolved) = transition_defaults();
    let mut graph = transition_graph(&resolved);
    let member = Member {
        id: SlotId::new("x").unwrap(),
        slot_type: SlotType::single(ValueType::Number),
        role: None,
    };
    let pair = InputDeclaration {
        id: SlotId::new("pair").unwrap(),
        label: "pair".to_owned(),
        slot_type: SlotType::bundle(Bundle::new(vec![member], false).unwrap()),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    };
    let pair = ui_node_of(StoredKind::Input(pair), "pair");
    let pair_id = pair.id();
    graph.nodes.push(pair);
    let plan = plan_owned_nodes(&graph, &resolved, &scenes, None).unwrap();
    let failed: Vec<Producer> = plan.errors.iter().map(|(node, _)| *node).collect();
    assert_eq!(failed, vec![Producer::UiNode(pair_id)]);
    let placed: Vec<SceneId> = (plan.nested.iter())
        .map(|(_, _, nested)| nested.scene)
        .collect();
    assert!(placed.contains(&CHECKERBOARD_ID) && placed.contains(&RADIAL_GRADIENT_ID));
}

pub(super) const COLOR_RAMP_ID: SceneId = SceneId::from_raw(70);
pub(super) const GLOWING_ID: SceneId = SceneId::from_raw(71);
const LINEAR_GRADIENT_ID: SceneId = SceneId::from_raw(77);

/// Glows by a function of a number computing an sRGB colour without alpha, as a raymarcher reads
/// its palette: what its input reads differs from what the Color Ramp it defaults to computes,
/// premultiplied in a space its own input picks at runtime.
const GLOWING: &str = r#"
```json5
{
    inputs: [{id: "color", type: {parameters: ["Number"], returns: {type: "Color", space: "srgb"}}}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "srgb"}}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    return vec4f(color(length(p)).rgb, 1.0);
}
```
"#;

/// The Glowing Brick, its unwired `color` placing the shipped Color Ramp, whose unwired `t` places
/// the shipped Linear Gradient.
pub(super) fn glowing_scenes() -> Scenes {
    let mut scenes = scenes();
    let shipped_brick_scene = |id, name, text: &str| {
        let source = BrickText::new(text.to_owned()).with_modules(shipped_modules());
        Scene::from_source(id, name, SceneHashes::of_whole_source(0), source)
    };
    let ramp_defaults = BTreeMap::from([(
        "coollab::Linear Gradient".parse().unwrap(),
        LINEAR_GRADIENT_ID,
    )]);
    scenes.insert_keeping_compiles(
        shipped_brick_scene(
            COLOR_RAMP_ID,
            "Color Ramp",
            include_str!("../../../../../../apps/editor/res/Library/Images/Color Ramp.clbbrick"),
        )
        .with_owned_entry_copies(ramp_defaults),
    );
    scenes.insert_keeping_compiles(shipped_brick_scene(
        LINEAR_GRADIENT_ID,
        "Linear Gradient",
        include_str!("../../../../../../apps/editor/res/Library/Images/Linear Gradient.clbbrick"),
    ));
    let defaults = BTreeMap::from([("coollab::Color Ramp".parse().unwrap(), COLOR_RAMP_ID)]);
    scenes.insert_keeping_compiles(
        brick_scene(GLOWING_ID, "Glowing", GLOWING).with_owned_entry_copies(defaults),
    );
    scenes
}

/// A function computing a colour in a space picked at runtime - the Color Ramp an unwired
/// function of a number computing a colour places - converted on its wire into a colour of
/// another encoding reads that space at runtime, as a value's conversion does.
#[test]
fn a_function_computing_a_colour_in_a_runtime_space_is_converted_on_its_wire() {
    let previewed = shown_last(vec![ui_node(GLOWING_ID, "glowing")], vec![]);
    compile_against(&previewed, &glowing_scenes()).unwrap();
}

/// The Color Ramp Glowing places into its `color` places nothing into its `t`, which Glowing
/// passes: a Linear Gradient there would never be read, its controls doing nothing.
#[test]
fn a_default_places_nothing_into_the_arguments_its_reader_passes() {
    let graph = shown_last(vec![ui_node(GLOWING_ID, "glowing")], vec![]).graph;
    let plan = plan_owned_nodes(&graph, &BTreeMap::new(), &glowing_scenes(), None).unwrap();
    let placed: Vec<SceneId> = (plan.nested.iter())
        .map(|(_, _, nested)| nested.scene)
        .collect();
    assert_eq!(placed, vec![COLOR_RAMP_ID]);
}

/// A colour, with alpha, wired into a function computing a colour without alpha is a constant
/// function of it, converted as a value: its alpha removed.
#[test]
fn a_colour_wired_into_a_function_of_a_colour_without_alpha_is_converted() {
    let colour = ValueDeclaration {
        label: "colour".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Color).with_alpha()),
        editing_spec: EditingSpec::default(),
    };
    let previewed = shown_last(
        vec![
            ui_node_of(StoredKind::Value(colour), "colour"),
            ui_node(GLOWING_ID, "glowing"),
        ],
        vec![connection(0, GRAPH_UI_NODE_PIN, 1, "color")],
    );
    compile_against(&previewed, &glowing_scenes()).unwrap();
}

const SPACED_ID: SceneId = SceneId::from_raw(72);

/// [`GLOWING`] reading its colours without alpha in the space its input `space` picks, known only
/// at runtime: what is wired into its `color` is converted into that space by its flags.
const SPACED: &str = r#"
```json5
{
    inputs: [
        {id: "color", type: {parameters: ["Number"], returns: {type: "Color", space: {input: "space"}}}},
        {id: "space", type: "ColorSpace", default: "oklab"},
    ],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "srgb"}}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    return vec4f(color(length(p)).rgb, 1.0);
}
```
"#;

/// A colour read without alpha in a space picked at runtime - converted by the flags of that
/// space, from the Color Ramp its unwired input places - codegens: a colour is a `vec4<f32>`
/// with alpha or not.
#[test]
fn a_colour_read_without_alpha_in_a_runtime_space_codegens() {
    let previewed = shown_last(vec![ui_node(SPACED_ID, "spaced")], vec![]);
    let mut scenes = glowing_scenes();
    let defaults = BTreeMap::from([("coollab::Color Ramp".parse().unwrap(), COLOR_RAMP_ID)]);
    scenes.insert_keeping_compiles(
        brick_scene(SPACED_ID, "Spaced", SPACED).with_owned_entry_copies(defaults),
    );
    compile_against(&previewed, &scenes).unwrap();
}

const TINTED_ID: SceneId = SceneId::from_raw(73);

/// A disk tinted by one sRGB colour without alpha.
const TINTED: &str = r#"
```json5
{
    inputs: [{id: "tint", type: "Color", space: "srgb"}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "srgb"}}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    return tint() * step(length(p), 0.5);
}
```
"#;

/// A colour, with alpha, wired into an input of a single colour without alpha is converted as a
/// value, into exactly that type: its alpha removed.
#[test]
fn a_colour_wired_into_a_colour_without_alpha_is_converted() {
    let colour = ValueDeclaration {
        label: "colour".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Color).with_alpha()),
        editing_spec: EditingSpec::default(),
    };
    let previewed = shown_last(
        vec![
            ui_node_of(StoredKind::Value(colour), "colour"),
            ui_node(TINTED_ID, "tinted"),
        ],
        vec![connection(0, GRAPH_UI_NODE_PIN, 1, "tint")],
    );
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(TINTED_ID, "Tinted", TINTED));
    compile_against(&previewed, &scenes).unwrap();
}

const CHECKS_ID: SceneId = SceneId::from_raw(74);
const FLICKERING_ID: SceneId = SceneId::from_raw(75);

/// An image: white and black squares.
const CHECKS: &str = r#"
```json5
{
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: {type: "Color", space: "srgb"}}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    let cell = floor(p * 4.0);
    let white = abs(cell.x + cell.y) % 2.0;
    return vec4f(vec3f(white), 1.0);
}
```
"#;

/// A function of a point and a time, which no function input reads at its point alone.
const FLICKERING: &str = r#"
```json5
{
    outputs: [{id: "main", type: {parameters: ["Position2D", "Number"], returns: {type: "Color", space: "srgb"}}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f, t: f32) -> vec4f {
    return vec4f(vec3f(fract(p.x + t)), 1.0);
}
```
"#;

/// [`glowing_scenes`], with the Checks and the Flickering.
fn glowing_and_images_scenes() -> Scenes {
    let mut scenes = glowing_scenes();
    scenes.insert_keeping_compiles(brick_scene(CHECKS_ID, "Checks", CHECKS));
    scenes.insert_keeping_compiles(brick_scene(FLICKERING_ID, "Flickering", FLICKERING));
    scenes
}

/// An image wired into a function of a number is read at the point the reader is evaluated at,
/// whatever numbers its code calls it at.
#[test]
fn an_image_into_a_function_of_a_number_is_read_at_the_reader_s_point() {
    let previewed = shown_last(
        vec![ui_node(CHECKS_ID, "checks"), ui_node(GLOWING_ID, "glowing")],
        vec![connection(0, "main", 1, "color")],
    );
    compile_against(&previewed, &glowing_and_images_scenes()).unwrap();
}

/// A function of a point and a number wired into a function of a number is refused at its wire:
/// nothing binds the number.
#[test]
fn a_function_of_the_point_and_a_number_into_a_function_input_is_refused() {
    let previewed = shown_last(
        vec![
            ui_node(FLICKERING_ID, "flickering"),
            ui_node(GLOWING_ID, "glowing"),
        ],
        vec![connection(0, "main", 1, "color")],
    );
    assert!(compile_against(&previewed, &glowing_and_images_scenes()).is_err());
}

const UNCLOSED_ID: SceneId = SceneId::from_raw(76);

/// A Brick whose code block is never closed.
const UNCLOSED: &str = r#"
```json5
{
    inputs: [{id: "color", type: {parameters: ["Number"], returns: {type: "Color", space: "srgb"}}}],
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 { return 0.0; }
"#;

/// A reader whose Brick does not parse is the error of its own UiNode, never of what is wired
/// into it.
#[test]
fn a_reader_that_does_not_parse_is_its_own_error() {
    let previewed = shown_last(
        vec![
            ui_node(CHECKS_ID, "checks"),
            ui_node(UNCLOSED_ID, "unclosed"),
        ],
        vec![connection(0, "main", 1, "color")],
    );
    let mut scenes = glowing_and_images_scenes();
    scenes.insert_keeping_compiles(brick_scene(UNCLOSED_ID, "Unclosed", UNCLOSED));
    let error = compile_against(&previewed, &scenes)
        .unwrap_err()
        .to_string();
    assert!(error.contains("'unclosed'"), "{error}");
}
