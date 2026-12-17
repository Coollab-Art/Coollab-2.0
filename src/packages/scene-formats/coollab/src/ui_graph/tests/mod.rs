use super::*;
use crate::{
    BrickText, BuiltInSource, ParticleRules, ParticleScene, ParticleSceneSettings, ParticleScenes,
};
use crate::{CompileTimeValues, PlacedAs, own_ui_node_value_key, shipped_modules};
use compiler::hir_graph::HirNode;
use compiler::ir::UpdateRate;
use compiler::ir::{HirBundle, HirBundleMember};
use compiler::particles::{Dimension, ParticleRule, ParticleShape};
use compiler::{CompileDebugOptions, compile_root};
use isf::IsfSource;
use runtime::operations::Executable;
use runtime::{AuthoredId, ValueKey};
use scene_format::{Placed, Scene, SceneHashes};
use shader_utils::NAGA_STACK_SIZE;
use slots::prelude::FrequencyValue;
use slots::{Bundle, SlotType};
use std::path::Path;
use std::sync::Arc;
use tasks::{Config, Tasks};

/// The rule the Brick `text` plays, reflected in 2D.
pub(super) fn particle_rule(text: &str) -> Arc<ParticleRule> {
    let brick = BrickText::new(text.to_owned());
    Arc::new(brick.reflect_rule(&shipped_modules()).unwrap())
}

/// The scene of the particle scene [`with_pack`] makes.
pub(super) const PACK: SceneId = SceneId::from_raw(20);

/// `scenes` and the particle scene `PACK` of UiNodes of `kinds`, placing `rules`, made against
/// them: a pack, packed in another particle scene; and `PACK` alone among the particle scenes.
pub(super) fn with_pack(
    scenes: Scenes,
    rules: &ParticleRules,
    kinds: Vec<StoredKind>,
) -> (Scenes, ParticleScenes) {
    with_pack_of(scenes, rules, UiGraph::of_kinds(PACK, kinds))
}

/// As [`with_pack`], the particle scene `PACK` being `ui_graph`, its wires included.
pub(super) fn with_pack_of(
    mut scenes: Scenes,
    rules: &ParticleRules,
    mut ui_graph: UiGraph,
) -> (Scenes, ParticleScenes) {
    ui_graph.scene = PACK;
    let pack = Arc::new(ParticleScene::new(
        ui_graph,
        ParticleSceneSettings {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
        },
        scenes.clone(),
        rules.clone(),
        ParticleScenes::new(),
    ));
    let hashes = SceneHashes::of_whole_source(20);
    scenes.insert_keeping_compiles(Scene::from_shared_source(
        PACK,
        "pack",
        hashes,
        pack.clone(),
    ));
    (scenes, ParticleScenes::from([(PACK, pack)]))
}

const GENERATOR: &str = r#"/*
{
  "DESCRIPTION": "generator",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "amount", "TYPE": "float", "DEFAULT": 0.5, "MIN": 0.0, "MAX": 1.0 }
  ]
}
*/
void main() { gl_FragColor = vec4(amount, 0.0, 0.0, 1.0); }
"#;

const POST_PROCESS: &str = r#"/*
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

/// [`POST_PROCESS`] with a vertex shader of its own ([`VERTEX_READING_THE_IMAGE`]): a pass, it
/// reads a stored image.
const POST_PROCESS_BY_TEXTURE: &str = POST_PROCESS;

/// A vertex shader reading `inputImage`'s size, which keeps it a texture of its pass.
const VERTEX_READING_THE_IMAGE: &str = r"void main() {
    isf_vertShaderInit();
    gl_Position.x += IMG_SIZE(inputImage).x * 0.0;
}";

/// A vertex shader reading no image.
const VERTEX: &str = "void main() { isf_vertShaderInit(); }";

/// [`POST_PROCESS`] gathering texels, which no read function expresses: it reads the texture of
/// what is wired in, beside its read functions.
const POST_PROCESS_GATHERING: &str = r#"/*
{
  "DESCRIPTION": "post process, gathering",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() {
    gl_FragColor = IMG_THIS_PIXEL(inputImage) + textureGather(inputImage, isf_FragNormCoord, 1);
}
"#;

/// Feeds itself back through a `PERSISTENT` buffer and reads `TIME`: two
/// placements share its function, and each keeps its own state, under
/// its own call path.
const TRAIL: &str = r#"/*
{
  "DESCRIPTION": "trail",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" }
  ],
  "PASSES": [
    { "TARGET": "trail", "PERSISTENT": true },
    {}
  ]
}
*/
void main() {
    vec4 previous = IMG_THIS_PIXEL(trail);
    vec4 current = IMG_THIS_PIXEL(inputImage) * (0.5 + 0.5 * sin(TIME));
    gl_FragColor = PASSINDEX == 0 ? max(previous * 0.9, current) : previous;
}
"#;

/// Parses, but its code does not compile.
const BROKEN: &str = r#"/*
{ "DESCRIPTION": "broken", "CATEGORIES": [], "INPUTS": [] }
*/
void main() { gl_FragColor = not_declared_anywhere; }
"#;

/// Its first pass reads the buffer the second writes: it compiles, with
/// a warning.
const READS_EARLY: &str = r#"/*
{
  "DESCRIPTION": "reads early",
  "CATEGORIES": [],
  "INPUTS": [],
  "PASSES": [{ "TARGET": "first" }, { "TARGET": "second" }, {}]
}
*/
void main() {
    if (PASSINDEX == 0) {
        gl_FragColor = IMG_THIS_PIXEL(second);
    } else {
        gl_FragColor = vec4(1.);
    }
}
"#;

/// The graph scene a test builds, as the graph it places is.
const GRAPH_ID: SceneId = SceneId::from_raw(0);
const GENERATOR_ID: SceneId = SceneId::from_raw(1);
const POST_ID: SceneId = SceneId::from_raw(2);
const MISSING_ID: SceneId = SceneId::from_raw(3);
const TRAIL_ID: SceneId = SceneId::from_raw(4);
const BROKEN_ID: SceneId = SceneId::from_raw(5);
const READS_EARLY_ID: SceneId = SceneId::from_raw(6);
const POST_BY_TEXTURE_ID: SceneId = SceneId::from_raw(8);
const POST_GATHERING_ID: SceneId = SceneId::from_raw(9);
const POST_GATHERING_PASS_ID: SceneId = SceneId::from_raw(10);

/// What a project derives its scenes to, here ISFs.
fn scenes() -> Scenes {
    let mut scenes = Scenes::new();
    for (id, name, fragment, vertex) in [
        (GENERATOR_ID, "generator.fs", GENERATOR, None),
        (POST_ID, "post.fs", POST_PROCESS, None),
        (TRAIL_ID, "trail.fs", TRAIL, None),
        (BROKEN_ID, "broken.fs", BROKEN, None),
        (READS_EARLY_ID, "reads_early.fs", READS_EARLY, None),
        (
            POST_BY_TEXTURE_ID,
            "post_by_texture.fs",
            POST_PROCESS_BY_TEXTURE,
            Some(VERTEX_READING_THE_IMAGE),
        ),
        (
            POST_GATHERING_ID,
            "post_gathering.fs",
            POST_PROCESS_GATHERING,
            None,
        ),
        (
            POST_GATHERING_PASS_ID,
            "post_gathering_pass.fs",
            POST_PROCESS_GATHERING,
            Some(VERTEX),
        ),
    ] {
        let mut isf = IsfSource::read_beside(Path::new("nowhere"), name, fragment).unwrap();
        isf.vertex = vertex.map(str::to_owned);
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(0),
            isf,
        ));
    }
    scenes
}

/// A graph, and the UiNode of it shown.
struct Previewed {
    graph: UiGraph,
    shown: UiNodeIndex,
}

/// `previewed` built as the preview shows it, each input left unwired fed the UiNodes its
/// defaults place, as the editor's document holds them ([`place_owned_defaults`]).
fn build_preview(previewed: &Previewed, scenes: &Scenes) -> Result<(HirGraph, Vec<Error>)> {
    let mut graph = previewed.graph.clone();
    place_owned_defaults(&mut graph, scenes, None)?;
    build_preview_graph(&graph, previewed.shown, scenes)
}

fn ui_node(scene: SceneId, label: &str) -> UiNode {
    ui_node_of(StoredKind::placing_scene(scene), label)
}

fn ui_node_of(kind: StoredKind, label: &str) -> UiNode {
    UiNode::new(NodeId::new(0, utils::stable_hash(label)), label, kind)
}

/// `owner`, a placement of `scene` labelled `label` nested in its input `input`, fed from its
/// output `output`: picked for it.
fn nesting(mut owner: UiNode, input: &str, scene: SceneId, label: &str, output: &str) -> UiNode {
    let id = owned_id(
        Producer::UiNode(owner.id()),
        &SlotId::new(input).unwrap(),
        scene,
    );
    let placement = Placement::new(
        id,
        label,
        Placed::Scene(scene, PlacedAs::Scene),
        CompileTimeValues::new(),
    );
    let nested = NestedUiPlacement {
        output: SlotId::new(output).unwrap(),
        placement,
    };
    let owner_placement = owner.placement_mut().unwrap();
    owner_placement
        .nested
        .insert(SlotId::new(input).unwrap(), nested);
    owner
}

/// A wire from the only output of the UiNode at `from`, an image, into
/// the input `input` of the UiNode at `to`.
fn wire(from: usize, to: usize, input: &str) -> UiConnection {
    connection(from, "image", to, input)
}

fn connection(from: usize, output: &str, to: usize, input: &str) -> UiConnection {
    UiConnection {
        from: UiNodeIndex(from),
        from_output: path(output),
        to: UiNodeIndex(to),
        to_input: path(input),
        conversion: None,
        bridge: BTreeMap::new(),
    }
}

/// `text`, a slot or a member of one: `pair.a`.
fn path(text: &str) -> SlotPath {
    SlotPath::parse(text).unwrap()
}

/// The graph is only worth anything if it reaches an executable, so
/// every case goes all the way through the compiler rather than inspecting
/// the `HirGraph` (whose shape nobody depends on).
fn compile(previewed: &Previewed) -> Result<()> {
    compile_against(previewed, &scenes())?;
    Ok(())
}

fn compile_against(previewed: &Previewed, scenes: &Scenes) -> Result<Executable> {
    Ok(compile_with_warnings(previewed, scenes)?.0)
}

/// Built, then compiled as the app compiles it: in a task, on workers
/// with the stack naga needs. Also the warnings of the build and of the
/// compile.
fn compile_with_warnings(
    previewed: &Previewed,
    scenes: &Scenes,
) -> Result<(Executable, Vec<Error>)> {
    let (graph, warnings) = build_preview(previewed, scenes)?;
    compile_graph(graph, warnings)
}

/// `graph` compiled as the app compiles it, `warnings` the build's.
fn compile_graph(graph: HirGraph, mut warnings: Vec<Error>) -> Result<(Executable, Vec<Error>)> {
    let tasks = Tasks::new(Config {
        worker_stack_size: Some(NAGA_STACK_SIZE),
        ..Config::default()
    })?;
    let compiled = tasks.run_and_wait("compile", |task| async move {
        compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
    });
    tasks.shutdown();
    let compiled = compiled?;
    warnings.extend(compiled.warnings);
    Ok((Arc::unwrap_or_clone(compiled.executable), warnings))
}

#[test]
fn single_generator_compiles() {
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(GENERATOR_ID, "generator")], vec![]),
        shown: UiNodeIndex(0),
    };
    compile(&previewed).unwrap();
}

#[test]
fn two_placements_of_the_same_scene_compile() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![
                ui_node(GENERATOR_ID, "generator 1"),
                ui_node(POST_ID, "post"),
                ui_node(GENERATOR_ID, "generator 2"),
            ],
            vec![wire(0, 1, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    // UiNode 2 is not upstream of the previewed one, so it must not even be built.
    compile(&previewed).unwrap();

    let both_upstream = Previewed {
        graph: UiGraph {
            connections: vec![wire(0, 1, "input_image"), wire(2, 1, "input_image")],
            ..previewed.graph
        },
        ..previewed
    };
    compile(&both_upstream).unwrap();
}

/// The UiNodes whose unwired inputs `executable` reads, by input.
fn unwired_inputs_read(executable: &Executable) -> Vec<(AuthoredId, String)> {
    executable
        .stored_reads()
        .unwrap()
        .into_iter()
        .filter_map(|read| match &read.key {
            ValueKey::AuthoredValue {
                scene,
                of: node,
                slot,
            } => {
                assert_eq!(*scene, GRAPH_ID);
                Some((*node, slot.to_string()))
            }
            ValueKey::Shared(_) | ValueKey::BuiltIn(_) => None,
        })
        .collect()
}

/// Two placements of one scene keep the values of their unwired inputs
/// apart, whatever their labels: each is keyed by its UiNode's id (the
/// collision `Node Identity.md` called a release blocker).
#[test]
fn two_placements_sharing_a_label_keep_separate_unwired_values() {
    let first = ui_node(GENERATOR_ID, "same");
    let generator = StoredKind::placing_scene(GENERATOR_ID);
    let second = UiNode::new(NodeId::new(1, 1), "same", generator);
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![first.clone(), ui_node(POST_ID, "post"), second.clone()],
            vec![wire(0, 1, "input_image"), wire(2, 1, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    let executable = compile_against(&previewed, &scenes()).unwrap();
    let mut read = unwired_inputs_read(&executable);
    read.sort();
    let mut expected = vec![
        (first.id().as_authored(), "amount".to_owned()),
        (second.id().as_authored(), "amount".to_owned()),
    ];
    expected.sort();
    assert_eq!(read, expected);
}

/// A label is display only: renaming a UiNode and compiling again keeps
/// the entries its unwired inputs read.
#[test]
fn a_renamed_ui_node_keeps_the_keys_of_its_unwired_inputs() {
    let read_with_label = |label: &str| {
        let mut generator = ui_node(GENERATOR_ID, "generator");
        generator.placement_mut().unwrap().label = label.to_owned();
        let previewed = Previewed {
            graph: UiGraph::new(GRAPH_ID, vec![generator], vec![]),
            shown: UiNodeIndex(0),
        };
        unwired_inputs_read(&compile_against(&previewed, &scenes()).unwrap())
    };
    assert_eq!(read_with_label("before"), read_with_label("after"));
}

/// An image pin the user left alone is filled in, so a post-process on its
/// own is a valid graph rather than a compile error.
#[test]
fn unwired_post_process_compiles() {
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(POST_ID, "post")], vec![]),
        shown: UiNodeIndex(0),
    };
    compile(&previewed).unwrap();
}

/// Two placements of an ISF with a `PERSISTENT` buffer and `TIME`, the second reading the first,
/// compile to one function more than one placement: the second's specialization for the first's
/// code, each call keeping its own state.
#[test]
fn a_stateful_scene_placed_twice_compiles_one_specialization_more() {
    let scenes = scenes();
    let alone = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(TRAIL_ID, "trail")], vec![]),
        shown: UiNodeIndex(0),
    };
    let twice = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(TRAIL_ID, "trail 1"), ui_node(TRAIL_ID, "trail 2")],
            vec![wire(0, 1, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    let function_count = |previewed| {
        compile_against(previewed, &scenes)
            .unwrap()
            .functions()
            .count()
    };
    // The ISF is a function, a call of it specialized for the code wired into it: the second
    // placement, reading the first, is one more function, the first the same as alone.
    assert_eq!(function_count(&twice), function_count(&alone) + 1);
}

/// A scene's states are named after what they are, not after the scene:
/// renamed, it declares the same ones, and a recompile keeps them.
#[test]
fn renaming_a_scene_keeps_its_state_ids() {
    let state_ids = |name: &str| {
        let isf = IsfSource::read_beside(Path::new("nowhere"), name, TRAIL).unwrap();
        let mut scenes = Scenes::new();
        scenes.insert_keeping_compiles(Scene::from_source(
            TRAIL_ID,
            name,
            SceneHashes::of_whole_source(0),
            isf,
        ));
        let previewed = Previewed {
            graph: UiGraph::new(GRAPH_ID, vec![ui_node(TRAIL_ID, "trail")], vec![]),
            shown: UiNodeIndex(0),
        };
        let executable = compile_against(&previewed, &scenes).unwrap();
        executable
            .functions()
            .flat_map(|(_, function)| function.code.states.keys().copied().collect::<Vec<_>>())
            .collect::<BTreeSet<_>>()
    };
    let before = state_ids("trail.fs");
    assert!(!before.is_empty());
    assert_eq!(state_ids("renamed.fs"), before);
}

/// The `Scenes` a project hands every build share each scene's compile: a recompile of the graph
/// while the last build lives compiles none of its scenes again - each function it calls is the
/// one the last build linked.
#[test]
fn a_scene_compiles_once_across_builds() {
    let scenes = scenes();
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(TRAIL_ID, "trail")], vec![]),
        shown: UiNodeIndex(0),
    };
    let called = |executable: &Executable| {
        (executable.functions())
            .map(|(_, function)| function.clone())
            .filter(|function| !Arc::ptr_eq(function, executable.entry_function()))
            .collect::<Vec<_>>()
    };
    let first = compile_against(&previewed, &scenes).unwrap();
    let second = compile_against(&previewed, &scenes.clone()).unwrap();
    let (first, second) = (called(&first), called(&second));
    assert!(!second.is_empty());
    for function in &second {
        assert!(first.iter().any(|linked| Arc::ptr_eq(linked, function)));
    }
}

/// A scene that does not compile is reported on the UiNode placing it,
/// though the scenes compile together.
#[test]
fn a_scene_that_does_not_compile_points_at_its_node() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(POST_ID, "post"), ui_node(BROKEN_ID, "broken")],
            vec![wire(1, 0, "input_image")],
        ),
        shown: UiNodeIndex(0),
    };
    let error = compile_against(&previewed, &scenes()).unwrap_err();
    assert_eq!(
        error.find::<AuthoredId>(),
        Some(&previewed.graph.nodes[1].id().as_authored())
    );
}

/// A scene that compiles degraded warns on the UiNode placing it.
#[test]
fn a_scene_s_warning_points_at_its_node() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(READS_EARLY_ID, "reads early")],
            vec![],
        ),
        shown: UiNodeIndex(0),
    };
    let (_, warnings) = compile_with_warnings(&previewed, &scenes()).unwrap();
    let [warning] = warnings.as_slice() else {
        panic!("expected one warning, got {warnings:?}");
    };
    assert_eq!(
        warning.find::<AuthoredId>(),
        Some(&previewed.graph.nodes[0].id().as_authored())
    );
}

#[test]
fn unknown_scene_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(MISSING_ID, "missing")], vec![]),
        shown: UiNodeIndex(0),
    };
    assert!(compile(&previewed).is_err());
}

/// Outside a particle scene, a renderer wired nothing draws nothing: its
/// error says where its particles are made.
#[test]
fn an_unwired_renderer_outside_a_particle_scene_points_to_one() {
    const SPRITES_ID: SceneId = SceneId::from_raw(7);
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(Scene::from_source(
        SPRITES_ID,
        "sprites",
        SceneHashes::of_whole_source(0),
        BuiltInSource {
            id: "particles.sprites".to_owned(),
        },
    ));
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![ui_node(SPRITES_ID, "sprites")], vec![]),
        shown: UiNodeIndex(0),
    };
    let error = build_preview(&previewed, &scenes).unwrap_err();
    assert!(
        (error.fixes().iter()).any(|fix| fix.contains("particle scene")),
        "{error:?}"
    );
}

#[test]
fn unknown_input_name_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(GENERATOR_ID, "gen"), ui_node(POST_ID, "post")],
            vec![wire(0, 1, "nope")],
        ),
        shown: UiNodeIndex(1),
    };
    assert!(compile(&previewed).is_err());
}

#[test]
fn a_cycle_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(POST_ID, "a"), ui_node(POST_ID, "b")],
            vec![wire(0, 1, "input_image"), wire(1, 0, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    assert!(compile(&previewed).is_err());
}

#[test]
fn a_previewed_ui_node_not_in_the_graph_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph::new(GRAPH_ID, vec![], vec![]),
        shown: UiNodeIndex(0),
    };
    assert!(compile(&previewed).is_err());
}

/// Split pins, generic inputs and scenes called on each row of a Table: the
/// scenes here are built in Rust, of numbers, so a test reads which
/// operand each call argument is.
mod scenes_of_numbers;

/// Bricks, each called with the code of the functions wired into it spliced into its own.
mod bricks;

/// What `Auto` reads baked where ISFs read each other.
mod bakes;

/// What a wire converts, built through the compiler for every wire `slots::plug` allows.
mod conversions;

/// Wires routed through the scenes of their bridge, placed as UiNodes the wire owns.
mod bridges;

/// Audio Levels, and the Spectrum and the Waveform drawn, hearing the audio their graph inherits.
mod audio;

/// A UiNode at a resolution scale renders what it places at that fraction of the render size, a
/// UiNode reading it at its own: the graph compiles, at half the resolution and at twice.
#[test]
fn a_ui_node_at_a_resolution_scale_compiles() {
    let previewed_at = |scale: f64| {
        let mut generator = ui_node(GENERATOR_ID, "generator");
        generator.placement_mut().unwrap().quality.resolution_scale =
            ResolutionScale::new(scale).unwrap();
        Previewed {
            graph: UiGraph::new(
                GRAPH_ID,
                vec![generator, ui_node(POST_ID, "post")],
                vec![wire(0, 1, "input_image")],
            ),
            shown: UiNodeIndex(1),
        }
    };
    compile(&previewed_at(0.5)).unwrap();
    compile(&previewed_at(2.)).unwrap();
}

/// A scene at a resolution scale, a UiNode in it at its own: the graph compiles, at half the
/// resolution, with its UiNode at twice (rendering at the render size itself).
#[test]
fn a_scene_at_a_resolution_scale_compiles() {
    let previewed_at = |scene_scale: f64, node_scale: f64| {
        let mut generator = ui_node(GENERATOR_ID, "generator");
        generator.placement_mut().unwrap().quality.resolution_scale =
            ResolutionScale::new(node_scale).unwrap();
        Previewed {
            graph: UiGraph {
                resolution_scale: ResolutionScale::new(scene_scale).unwrap(),
                ..UiGraph::new(
                    GRAPH_ID,
                    vec![generator, ui_node(POST_ID, "post")],
                    vec![wire(0, 1, "input_image")],
                )
            },
            shown: UiNodeIndex(1),
        }
    };
    compile(&previewed_at(0.5, 1.)).unwrap();
    compile(&previewed_at(0.5, 2.)).unwrap();
}
