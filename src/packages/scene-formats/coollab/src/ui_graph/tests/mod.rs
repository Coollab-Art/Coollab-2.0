use super::*;
use crate::{PlacedScene, own_ui_node_value_key};
use compiler::hir_graph::HirNode;
use compiler::ir::{HirBundle, HirBundleMember};
use isf::IsfSource;
use runtime::operations::Executable;
use runtime::{UiNodePath, ValueKey};
use scene_format::{Scene, SceneHashes};
use shader_utils::NAGA_STACK_SIZE;
use slots::{Bundle, SlotType};
use std::path::Path;
use std::sync::Arc;
use tasks::{Config, Tasks};

/// The scene of the particle scene [`with_pack`] makes.
pub(super) const PACK: SceneId = SceneId::from_raw(20);

/// `scenes` and the particle scene `PACK` of UiNodes of `kinds`, placing `rules`, made against
/// them: a pack, packed in another particle scene; and `PACK` alone among the particle scenes.
pub(super) fn with_pack(
    scenes: Scenes,
    rules: &crate::ParticleRules,
    kinds: Vec<UiNodeKind>,
) -> (Scenes, crate::ParticleScenes) {
    with_pack_of(scenes, rules, UiGraph::of_kinds(PACK, kinds))
}

/// As [`with_pack`], the particle scene `PACK` being `ui_graph`, its wires included.
pub(super) fn with_pack_of(
    mut scenes: Scenes,
    rules: &crate::ParticleRules,
    mut ui_graph: UiGraph,
) -> (Scenes, crate::ParticleScenes) {
    ui_graph.scene = PACK;
    let pack = Arc::new(crate::ParticleScene::new(
        ui_graph,
        crate::ParticleSceneSettings {
            dimension: compiler::particles::Dimension::Two,
            shape: compiler::particles::ParticleShape::Disk,
        },
        scenes.clone(),
        rules.clone(),
        crate::ParticleScenes::new(),
    ));
    let hashes = SceneHashes::of_whole_source(20);
    scenes.insert_keeping_compiles(Scene::from_shared_source(
        PACK,
        "pack",
        hashes,
        pack.clone(),
    ));
    (scenes, crate::ParticleScenes::from([(PACK, pack)]))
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

/// What a project derives its scenes to, here ISFs.
fn scenes() -> Scenes {
    let mut scenes = Scenes::new();
    for (id, name, fragment) in [
        (GENERATOR_ID, "generator.fs", GENERATOR),
        (POST_ID, "post.fs", POST_PROCESS),
        (TRAIL_ID, "trail.fs", TRAIL),
        (BROKEN_ID, "broken.fs", BROKEN),
        (READS_EARLY_ID, "reads_early.fs", READS_EARLY),
    ] {
        let isf = IsfSource::read_beside(Path::new("nowhere"), name, fragment).unwrap();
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

/// `previewed` built as the preview shows it.
fn build_preview(previewed: &Previewed, scenes: &Scenes) -> Result<(HirGraph, Vec<Error>)> {
    build_preview_graph(&previewed.graph, previewed.shown, scenes)
}

fn ui_node(scene: SceneId, instance_label: &str) -> UiNode {
    ui_node_of(UiNodeKind::Scene(PlacedScene::new(scene)), instance_label)
}

fn ui_node_of(kind: UiNodeKind, instance_label: &str) -> UiNode {
    UiNode {
        input_default: None,
        instance_label: instance_label.into(),
        id: NodeId::new(0, utils::stable_hash(instance_label)),
        kind,
        update_rate: UpdateRate::EveryFrame,
        split_inputs: BTreeSet::new(),
        enabled: true,
        compile_time_values: Default::default(),
        filter: Default::default(),
    }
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
        compiler::compile_root(Box::new(graph), &task).await
    });
    tasks.shutdown();
    let (executable, compile_warnings) = compiled?;
    warnings.extend(compile_warnings);
    Ok((executable, warnings))
}

#[test]
fn single_generator_compiles() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(GENERATOR_ID, "generator")],
            connections: vec![],
        },
        shown: UiNodeIndex(0),
    };
    compile(&previewed).unwrap();
}

#[test]
fn two_placements_of_the_same_scene_compile() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(GENERATOR_ID, "generator 1"),
                ui_node(POST_ID, "post"),
                ui_node(GENERATOR_ID, "generator 2"),
            ],
            connections: vec![wire(0, 1, "input_image")],
        },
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
fn unwired_inputs_read(executable: &Executable) -> Vec<(NodeId, String)> {
    executable
        .stored_reads()
        .unwrap()
        .into_iter()
        .filter_map(|read| match &read.key {
            ValueKey::UnwiredNodeInput { scene, node, slot } => {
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
    let mut second = ui_node(GENERATOR_ID, "same");
    second.id = NodeId::new(1, 1);
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![first.clone(), ui_node(POST_ID, "post"), second.clone()],
            connections: vec![wire(0, 1, "input_image"), wire(2, 1, "input_image")],
        },
        shown: UiNodeIndex(1),
    };
    let executable = compile_against(&previewed, &scenes()).unwrap();
    let mut read = unwired_inputs_read(&executable);
    read.sort();
    let mut expected = vec![
        (first.id, "amount".to_owned()),
        (second.id, "amount".to_owned()),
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
        generator.instance_label = label.to_owned();
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![generator],
                connections: vec![],
            },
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
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(POST_ID, "post")],
            connections: vec![],
        },
        shown: UiNodeIndex(0),
    };
    compile(&previewed).unwrap();
}

/// Two placements of an ISF with a `PERSISTENT` buffer and `TIME` call
/// one function, whose builtins it declares once, each call keeping its
/// own state.
#[test]
fn two_placements_of_a_stateful_scene_call_one_function() {
    let scenes = scenes();
    let alone = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(TRAIL_ID, "trail")],
            connections: vec![],
        },
        shown: UiNodeIndex(0),
    };
    let twice = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(TRAIL_ID, "trail 1"), ui_node(TRAIL_ID, "trail 2")],
            connections: vec![wire(0, 1, "input_image")],
        },
        shown: UiNodeIndex(1),
    };
    let function_count = |previewed| {
        compile_against(previewed, &scenes)
            .unwrap()
            .functions()
            .count()
    };
    // The graph's own, and the ISF's, the same whether it is placed once
    // or twice.
    assert_eq!(function_count(&twice), function_count(&alone));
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
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(TRAIL_ID, "trail")],
                connections: vec![],
            },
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

/// The `Scenes` a project hands every build share each scene's
/// compile: a recompile of the graph compiles none of its scenes again.
#[test]
fn a_scene_compiles_once_across_builds() {
    let scenes = scenes();
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(GENERATOR_ID, "generator")],
            connections: vec![],
        },
        shown: UiNodeIndex(0),
    };
    let executable = || {
        let scene = scenes.get(GENERATOR_ID).unwrap();
        scene
            .callee_for(&BoundSlots::default())
            .unwrap()
            .compiled()
            .unwrap()
            .executable
            .clone()
    };
    compile_against(&previewed, &scenes).unwrap();
    let first = executable();
    compile_against(&previewed, &scenes.clone()).unwrap();
    let second = executable();
    assert!(Arc::ptr_eq(&first, &second));
}

/// A scene that does not compile is reported on the UiNode placing it,
/// though the scenes compile together.
#[test]
fn a_scene_that_does_not_compile_points_at_its_node() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(POST_ID, "post"), ui_node(BROKEN_ID, "broken")],
            connections: vec![wire(1, 0, "input_image")],
        },
        shown: UiNodeIndex(0),
    };
    let error = compile_against(&previewed, &scenes()).unwrap_err();
    assert_eq!(error.find::<NodeId>(), Some(&previewed.graph.nodes[1].id));
}

/// A scene that compiles degraded warns on the UiNode placing it.
#[test]
fn a_scene_s_warning_points_at_its_node() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(READS_EARLY_ID, "reads early")],
            connections: vec![],
        },
        shown: UiNodeIndex(0),
    };
    let (_, warnings) = compile_with_warnings(&previewed, &scenes()).unwrap();
    let [warning] = warnings.as_slice() else {
        panic!("expected one warning, got {warnings:?}");
    };
    assert_eq!(warning.find::<NodeId>(), Some(&previewed.graph.nodes[0].id));
}

#[test]
fn unknown_scene_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(MISSING_ID, "missing")],
            connections: vec![],
        },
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
        crate::BuiltInSource {
            id: "particles.sprites".to_owned(),
        },
    ));
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(SPRITES_ID, "sprites")],
            connections: vec![],
        },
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
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(GENERATOR_ID, "gen"), ui_node(POST_ID, "post")],
            connections: vec![wire(0, 1, "nope")],
        },
        shown: UiNodeIndex(1),
    };
    assert!(compile(&previewed).is_err());
}

#[test]
fn a_cycle_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(POST_ID, "a"), ui_node(POST_ID, "b")],
            connections: vec![wire(0, 1, "input_image"), wire(1, 0, "input_image")],
        },
        shown: UiNodeIndex(1),
    };
    assert!(compile(&previewed).is_err());
}

#[test]
fn a_previewed_ui_node_not_in_the_graph_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![],
            connections: vec![],
        },
        shown: UiNodeIndex(0),
    };
    assert!(compile(&previewed).is_err());
}

/// Split pins, generic inputs and UiNodes applied to every row: the
/// scenes here are built in Rust, of numbers, so a test reads which
/// operand each call argument is.
mod scenes_of_numbers {
    use super::*;
    use crate::BuiltInSource;
    use compiler::hir_graph::HirGraph;
    use compiler::ir::{HirConstant, HirParameterDyn};
    use compiler::pin::InputPinGroup;
    use compiler::table::HirLoadCsv;
    use runtime::operations::prelude::DataType;
    use runtime::operations::prelude::{DataFunction, OpIndex, Operand, Operation};
    use runtime::operations::{OpCall, OpConvert, OpForEachRow, RowArgument};
    use scene_format::{Loaded, SceneFormat};
    use slots::prelude::{IntegerValue, NumberValue, PathValue};
    use slots::{
        Accepts, BundleContract, DomainFit, Encoding, FloatWidth, InputSlot, InputSlotContract,
        IntWidth, Interface, LeafType, NormalizedToNumber, NormalizedWidth, OutputSlot,
        OutputSlotContract, Produces, ResolvedDomainFit, SlotId, ValueType, ValueTypeStep,
        WireReading,
    };
    use tasks::TaskContext;

    /// A scene of numbers, by what it does.
    #[derive(Debug, Clone, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    enum NumberScene {
        /// Outputs `pair`: the number `a`, 1, and the integer `b`, 2.
        Pair,
        /// Outputs the number `n`, 5.
        Five,
        /// Outputs its number input `x` as `out`.
        TakesNumber,
        /// Outputs its input `pair`, a number `a` and an integer `b`, as
        /// `pair`.
        TakesPair,
        /// Takes `nested`: a `pair` as `TakesPair` takes it, and a number
        /// `c`, which it outputs as `out`.
        TakesNested,
        /// Outputs `rows`, a Table of a number column `x` and an integer
        /// column `n`, loaded from a CSV.
        Rows,
        /// Outputs its number input `x` as `out`, and takes a number
        /// `factor` it reads nothing of.
        TakesNumberAndFactor,
        /// Outputs its input `level`, a Normalized, as `out`.
        TakesLevel,
    }

    const PAIR_ID: SceneId = SceneId::from_raw(10);
    const FIVE_ID: SceneId = SceneId::from_raw(11);
    const TAKES_NUMBER_ID: SceneId = SceneId::from_raw(12);
    const TAKES_PAIR_ID: SceneId = SceneId::from_raw(13);
    const TAKES_NESTED_ID: SceneId = SceneId::from_raw(14);
    const ROWS_ID: SceneId = SceneId::from_raw(15);
    const FIRST_ROWS_ID: SceneId = SceneId::from_raw(16);
    const TAKES_NUMBER_AND_FACTOR_ID: SceneId = SceneId::from_raw(17);
    const ON_EACH_ROW_ID: SceneId = SceneId::from_raw(18);
    const DOUBLE_X_ID: SceneId = SceneId::from_raw(19);
    const DOUBLE_Z_ID: SceneId = SceneId::from_raw(20);
    const TAKES_LEVEL_ID: SceneId = SceneId::from_raw(21);

    impl SceneFormat for NumberScene {
        fn interface(&self) -> Result<(Interface, Vec<Error>)> {
            let interface = match self {
                NumberScene::Pair => Interface {
                    inputs: Vec::new(),
                    outputs: vec![pair_output()],
                    functions: Vec::new(),
                },
                NumberScene::Five => Interface {
                    inputs: Vec::new(),
                    outputs: vec![OutputSlot::new(number_output("n"))],
                    functions: Vec::new(),
                },
                NumberScene::TakesNumber => Interface {
                    inputs: vec![InputSlot::new(number_input("x"))],
                    outputs: vec![OutputSlot::new(number_output("out"))],
                    functions: Vec::new(),
                },
                NumberScene::TakesNumberAndFactor => Interface {
                    inputs: vec![
                        InputSlot::new(number_input("x")),
                        InputSlot::new(number_input("factor")),
                    ],
                    outputs: vec![OutputSlot::new(number_output("out"))],
                    functions: Vec::new(),
                },
                NumberScene::TakesLevel => Interface {
                    inputs: vec![InputSlot::new(InputSlotContract::new(
                        id("level"),
                        LeafType::single(ValueType::Normalized),
                        Accepts::List(vec![Encoding::Normalized(NormalizedWidth::F64)]),
                    ))],
                    outputs: vec![OutputSlot::new(OutputSlotContract::new(
                        id("out"),
                        LeafType::single(ValueType::Normalized),
                        Produces::AtRuntime,
                    ))],
                    functions: Vec::new(),
                },
                NumberScene::TakesPair => Interface {
                    inputs: vec![InputSlot::new(pair_input())],
                    outputs: vec![pair_output()],
                    functions: Vec::new(),
                },
                NumberScene::TakesNested => Interface {
                    inputs: vec![InputSlot::new(InputSlotContract::bundle(
                        id("nested"),
                        BundleContract::new(vec![pair_input(), number_input("c")], false).unwrap(),
                    ))],
                    outputs: vec![OutputSlot::new(number_output("out"))],
                    functions: Vec::new(),
                },
                NumberScene::Rows => Interface {
                    inputs: Vec::new(),
                    outputs: vec![OutputSlot::new(OutputSlotContract::bundle(
                        id("rows"),
                        BundleContract::new(
                            vec![
                                column_output("x", ValueType::Number),
                                column_output("n", ValueType::Integer),
                            ],
                            true,
                        )
                        .unwrap(),
                    ))],
                    functions: Vec::new(),
                },
            };
            Ok((interface, Vec::new()))
        }

        fn load(&self, _: &str) -> Result<Loaded> {
            Ok(Loaded::called(self.interface()?))
        }

        async fn build_graph(
            &self,
            _: &str,
            _: &BoundSlots,
            _: &TaskContext,
        ) -> Result<(HirGraph, Vec<Error>)> {
            let mut graph = HirGraph::new();
            match self {
                NumberScene::Pair => {
                    let mut pair = HirBundle::new(pair_bundle());
                    let a = graph.add_node(HirConstant::new(NumberValue(1.0)));
                    pair.input_pin("a")?.connect(a)?;
                    let b = graph.add_node(HirConstant::new(IntegerValue(2)));
                    pair.input_pin("b")?.connect(b)?;
                    let pair = graph.add_node(pair);
                    graph.add_output("pair", pair);
                }
                NumberScene::Five => {
                    let five = graph.add_node(HirConstant::new(NumberValue(5.0)));
                    graph.add_output("n", five);
                }
                NumberScene::TakesNumber | NumberScene::TakesNumberAndFactor => {
                    let x = graph.add_node(HirParameterDyn::new(0, DataType::NUMBER));
                    graph.add_output("out", x);
                }
                NumberScene::TakesLevel => {
                    let level = graph.add_node(HirParameterDyn::new(0, DataType::NORMALIZED));
                    graph.add_output("out", level);
                }
                NumberScene::TakesPair => {
                    let pair = graph.add_node(HirParameterDyn::new(
                        0,
                        DataType::Slot(SlotType::bundle(pair_bundle())),
                    ));
                    graph.add_output("pair", pair);
                }
                NumberScene::TakesNested => {
                    let (interface, _) = self.interface()?;
                    let nested = interface.inputs[0].contract.slot_type();
                    let SlotType::Bundle { bundle, .. } = nested.clone() else {
                        unreachable!("a Bundle contract is a Bundle");
                    };
                    let nested = graph.add_node(HirParameterDyn::new(0, DataType::Slot(nested)));
                    let c = {
                        let mut c = HirBundleMember::new(bundle, &id("c"))?;
                        c.bundle.connect(nested)?;
                        graph.add_node(c)
                    };
                    graph.add_output("out", c);
                }
                NumberScene::Rows => {
                    let (interface, _) = self.interface()?;
                    let table = interface.outputs[0]
                        .contract
                        .slot_type()
                        .as_table()
                        .expect("the rows are a Table");
                    let path = graph.add_node(HirConstant::new(PathValue::new("rows.csv")));
                    let mut rows = HirLoadCsv::new(table)?;
                    rows.path.connect(path);
                    let rows = graph.add_node(rows);
                    graph.add_output("rows", rows);
                }
            }
            Ok((graph, Vec::new()))
        }
    }

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn number_input(slot: &str) -> InputSlotContract {
        InputSlotContract::new(
            id(slot),
            LeafType::single(ValueType::Number),
            Accepts::List(vec![Encoding::Number(FloatWidth::F64)]),
        )
    }

    /// The input `pair`: a number `a` and an integer `b`.
    fn pair_input() -> InputSlotContract {
        let integer = InputSlotContract::new(
            id("b"),
            LeafType::single(ValueType::Integer),
            Accepts::List(vec![Encoding::Integer(IntWidth::I64)]),
        );
        InputSlotContract::bundle(
            id("pair"),
            BundleContract::new(vec![number_input("a"), integer], false).unwrap(),
        )
    }

    fn number_output(slot: &str) -> OutputSlotContract {
        OutputSlotContract::new(
            id(slot),
            LeafType::single(ValueType::Number),
            Produces::AtRuntime,
        )
    }

    fn column_output(slot: &str, value_type: ValueType) -> OutputSlotContract {
        OutputSlotContract::new(id(slot), LeafType::list(value_type), Produces::AtRuntime)
    }

    fn pair_output() -> OutputSlot {
        let integer = OutputSlotContract::new(
            id("b"),
            LeafType::single(ValueType::Integer),
            Produces::AtRuntime,
        );
        OutputSlot::new(OutputSlotContract::bundle(
            id("pair"),
            BundleContract::new(vec![number_output("a"), integer], false).unwrap(),
        ))
    }

    fn pair_bundle() -> Bundle {
        let SlotType::Bundle { bundle, .. } = pair_output().contract.slot_type() else {
            unreachable!("a Bundle contract is a Bundle");
        };
        bundle
    }

    fn number_scenes() -> Scenes {
        let mut scenes = Scenes::new();
        for (id, name, scene) in [
            (PAIR_ID, "pair", NumberScene::Pair),
            (FIVE_ID, "five", NumberScene::Five),
            (TAKES_NUMBER_ID, "takes number", NumberScene::TakesNumber),
            (TAKES_PAIR_ID, "takes pair", NumberScene::TakesPair),
            (TAKES_NESTED_ID, "takes nested", NumberScene::TakesNested),
            (ROWS_ID, "rows", NumberScene::Rows),
            (
                TAKES_NUMBER_AND_FACTOR_ID,
                "takes number and factor",
                NumberScene::TakesNumberAndFactor,
            ),
            (TAKES_LEVEL_ID, "takes level", NumberScene::TakesLevel),
        ] {
            scenes.insert_keeping_compiles(Scene::from_source(
                id,
                name,
                SceneHashes::of_whole_source(0),
                scene,
            ));
        }
        // Takes any Table, generic, and outputs its first rows: the
        // same Table.
        let first_rows = BuiltInSource {
            id: "table.keep_first_rows".to_owned(),
        };
        scenes.insert_keeping_compiles(Scene::from_source(
            FIRST_ROWS_ID,
            "first rows",
            SceneHashes::of_whole_source(0),
            first_rows,
        ));
        // Calls a function picked for it, giving a number, on each row
        // of any Table; and two such functions, of the number `x` and
        // of the number `z`.
        for (id, name, built_in) in [
            (ON_EACH_ROW_ID, "on each row", "test.on_each_row"),
            (DOUBLE_X_ID, "double x", "test.double_x"),
            (DOUBLE_Z_ID, "double z", "test.double_z"),
        ] {
            let source = BuiltInSource {
                id: built_in.to_owned(),
            };
            scenes.insert_keeping_compiles(Scene::from_source(
                id,
                name,
                SceneHashes::of_whole_source(0),
                source,
            ));
        }
        scenes
    }

    /// Rows of a number `x` and an integer `n` into Call on each row,
    /// `picked` for its function.
    fn rows_on_each_row(picked: Option<SceneId>) -> Previewed {
        let mut on_each_row = PlacedScene::new(ON_EACH_ROW_ID);
        on_each_row
            .picks
            .extend(picked.map(|picked| (id("function"), picked)));
        let on_each_row = ui_node_of(UiNodeKind::Scene(on_each_row), "on each row");
        Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(ROWS_ID, "rows"), on_each_row],
                connections: vec![connection(0, "rows", 1, "table")],
            },
            shown: UiNodeIndex(1),
        }
    }

    /// The scene picked for a function slot is called: it compiles with
    /// the graph, whichever fitting scene is picked.
    #[test]
    fn the_scene_picked_for_a_function_slot_is_called() {
        for picked in [DOUBLE_X_ID, TAKES_NUMBER_ID] {
            let scenes = number_scenes();
            compile_against(&rows_on_each_row(Some(picked)), &scenes).unwrap();
            let callee = scenes
                .get(picked)
                .unwrap()
                .callee_for(&BoundSlots::default())
                .unwrap();
            assert!(callee.compiled().is_ok(), "{picked}");
        }
    }

    /// No scene picked, one gone, or one that does not fit the slot is
    /// the user's to fix, on the UiNode.
    #[test]
    fn a_missing_gone_or_misfit_pick_is_an_error_on_its_ui_node() {
        for picked in [None, Some(MISSING_ID), Some(DOUBLE_Z_ID), Some(PAIR_ID)] {
            let previewed = rows_on_each_row(picked);
            let error = build_preview(&previewed, &number_scenes()).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User, "{picked:?}");
            assert_eq!(
                error.find::<NodeId>(),
                Some(&previewed.graph.nodes[1].id),
                "{picked:?}"
            );
        }
    }

    /// Each call of an entry function, by the label of the UiNode placing it.
    type CallsByLabel = BTreeMap<String, (OpIndex, OpCall)>;

    /// `graph` compiled: its entry function, and each call in it, by
    /// the label of the UiNode placing it.
    fn calls(previewed: &Previewed) -> Result<(Arc<DataFunction>, CallsByLabel)> {
        let executable = compile_against(previewed, &number_scenes())?;
        let function = executable.entry_function().clone();
        let calls = function
            .code
            .operations
            .iter()
            .enumerate()
            .filter_map(|(index, operation)| match operation {
                Operation::Call(call) => Some((
                    function.label(OpIndex(index))?.to_owned(),
                    (OpIndex(index), call.clone()),
                )),
                _ => None,
            })
            .collect();
        Ok((function, calls))
    }

    /// What each argument of `call` reads.
    fn arguments(call: &OpCall) -> Vec<Operand> {
        call.arguments
            .iter()
            .map(|argument| argument.from)
            .collect()
    }

    fn output_of(call: OpIndex, output: usize) -> Operand {
        Operand::Op { op: call, output }
    }

    /// A generic input is bound to the type wired into it, which an
    /// output the same as it gives on: through two UiNodes keeping the
    /// first rows, the Table comes out of the type it went in.
    #[test]
    fn a_generic_input_is_bound_through_a_chain_of_ui_nodes() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(FIRST_ROWS_ID, "first"),
                    ui_node(FIRST_ROWS_ID, "second"),
                ],
                connections: vec![
                    connection(0, "rows", 1, "table"),
                    connection(1, "kept", 2, "table"),
                ],
            },
            shown: UiNodeIndex(2),
        };
        let scenes = number_scenes();
        let (graph, _) = build_preview(&previewed, &scenes).unwrap();
        let rows_type = scenes.interface(ROWS_ID).unwrap().outputs[0]
            .contract
            .slot_type();
        let [output] = &graph.output_pin_specs()[..] else {
            panic!("the graph has one output");
        };
        assert_eq!(output.pin_type, DataType::Slot(rows_type).into());
        compile_against(&previewed, &scenes).unwrap();
    }

    /// The calls per row of a compiled graph's entry function, in order.
    fn per_row_ops(previewed: &Previewed) -> Result<Vec<OpForEachRow>> {
        let executable = compile_against(previewed, &number_scenes())?;
        Ok(executable
            .entry_function()
            .code
            .operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::ForEachRow(op) => Some(op.clone()),
                _ => None,
            })
            .collect())
    }

    /// A Table wired into an input taking one number applies the UiNode
    /// to every row, the input reading the column of its id; its output
    /// is a column, one number per row.
    #[test]
    fn a_table_into_an_input_of_one_value_applies_the_ui_node_to_every_row() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(TAKES_NUMBER_ID, "takes number"),
                ],
                connections: vec![connection(0, "rows", 1, "x")],
            },
            shown: UiNodeIndex(1),
        };
        let (graph, _) = build_preview(&previewed, &number_scenes()).unwrap();
        let [output] = &graph.output_pin_specs()[..] else {
            panic!("the graph has one output");
        };
        assert_eq!(output.pin_type, DataType::NUMBER_BUFFER.into());
        let [per_row] = &per_row_ops(&previewed).unwrap()[..] else {
            panic!("one UiNode is applied to every row");
        };
        assert!(matches!(per_row.arguments[..], [RowArgument::Row { .. }]));
        assert_eq!(
            per_row.call_site,
            Some(UiNodePath::of_ui_node(previewed.graph.nodes[1].id))
        );
    }

    /// The input wired one value gives it to every row.
    #[test]
    fn an_input_wired_one_value_is_shared_by_every_row() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(FIVE_ID, "five"),
                    ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes number and factor"),
                ],
                connections: vec![
                    connection(0, "rows", 2, "x"),
                    connection(1, "n", 2, "factor"),
                ],
            },
            shown: UiNodeIndex(2),
        };
        let [per_row] = &per_row_ops(&previewed).unwrap()[..] else {
            panic!("one UiNode is applied to every row");
        };
        assert!(matches!(
            per_row.arguments[..],
            [RowArgument::Row { .. }, RowArgument::Shared(_)]
        ));
    }

    /// An input left unwired on a UiNode applied to every row reads the
    /// entry its pin sets, keyed as when it is not applied per row.
    #[test]
    fn an_unwired_input_of_a_ui_node_applied_per_row_reads_its_pins_entry() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                ],
                connections: vec![connection(0, "rows", 1, "x")],
            },
            shown: UiNodeIndex(1),
        };
        let executable = compile_against(&previewed, &number_scenes()).unwrap();
        let factor = ValueKey::UnwiredNodeInput {
            scene: GRAPH_ID,
            node: previewed.graph.nodes[1].id,
            slot: path("factor"),
        };
        assert!(
            executable
                .stored_reads()
                .unwrap()
                .iter()
                .any(|read| read.key == factor)
        );
    }

    /// A UiNode applied to every row gives a column, which applies the
    /// next UiNode taking one value to every row in turn.
    #[test]
    fn a_column_out_of_one_ui_node_applied_per_row_feeds_the_next_per_row() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(TAKES_NUMBER_ID, "first"),
                    ui_node(TAKES_NUMBER_AND_FACTOR_ID, "second"),
                ],
                connections: vec![connection(0, "rows", 1, "x"), connection(1, "out", 2, "x")],
            },
            shown: UiNodeIndex(2),
        };
        assert_eq!(per_row_ops(&previewed).unwrap().len(), 2);
    }

    /// A Table with no column for the input is the user's to fix: by
    /// name, or a role; a column of integers does not feed a number.
    #[test]
    fn a_table_with_no_column_for_the_input_is_an_error() {
        for input in ["factor", "x"] {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node(FIRST_ROWS_ID, "first"),
                        ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                    ],
                    connections: vec![
                        connection(0, "rows", 1, "table"),
                        connection(1, "kept.n", 2, input),
                    ],
                },
                shown: UiNodeIndex(2),
            };
            let error = build_preview(&previewed, &number_scenes()).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User, "{input}");
        }
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                ],
                connections: vec![connection(0, "rows", 1, "factor")],
            },
            shown: UiNodeIndex(1),
        };
        let error = build_preview(&previewed, &number_scenes()).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    /// A generic input wired nothing has no type to be bound to.
    #[test]
    fn a_generic_input_wired_nothing_is_an_error() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(FIRST_ROWS_ID, "first")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        assert!(build_preview(&previewed, &number_scenes()).is_err());
    }

    /// A wire from the member `a` of a split output reads that member's
    /// output of the call alone.
    #[test]
    fn a_wire_from_an_output_member_reads_that_member_alone() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(PAIR_ID, "pair"),
                    ui_node(TAKES_NUMBER_ID, "takes number"),
                ],
                connections: vec![connection(0, "pair.a", 1, "x")],
            },
            shown: UiNodeIndex(1),
        };
        let (_, calls) = calls(&previewed).unwrap();
        let (pair, _) = calls["pair"];
        assert_eq!(arguments(&calls["takes number"].1), [output_of(pair, 0)]);
    }

    /// The conversion op feeding the argument of the call `label`.
    fn conversion_into(previewed: &Previewed, label: &str) -> OpConvert {
        let (function, calls) = calls(previewed).unwrap();
        let Operand::Op { op, .. } = arguments(&calls[label].1)[0] else {
            panic!("the argument is an op's output");
        };
        match &function.code.operations[op.0] {
            Operation::Convert(convert) => convert.clone(),
            other => panic!("the argument is converted, not {other:?}"),
        }
    }

    /// An integer is a subtype of a number: it plugs without asking, and
    /// the compiled graph widens it explicitly.
    #[test]
    fn an_integer_wired_into_a_number_input_is_widened() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(PAIR_ID, "pair"),
                    ui_node(TAKES_NUMBER_ID, "takes number"),
                ],
                connections: vec![connection(0, "pair.b", 1, "x")],
            },
            shown: UiNodeIndex(1),
        };
        let widened = conversion_into(&previewed, "takes number");
        assert_eq!(
            widened.conversion.value.value_type_step,
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(widened.to, DataType::NUMBER);
    }

    fn number_into_level(conversion: Option<Conversion>) -> Previewed {
        let mut wire = connection(0, "n", 1, "level");
        wire.conversion = conversion;
        Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(TAKES_LEVEL_ID, "takes level"),
                ],
                connections: vec![wire],
            },
            shown: UiNodeIndex(1),
        }
    }

    /// A number into a Normalized can leave [0, 1]: narrowed into one,
    /// clamped by default, wrapped when the wire says so.
    #[test]
    fn a_wire_s_choice_is_the_conversion_inserted() {
        let clamped = conversion_into(&number_into_level(None), "takes level");
        assert_eq!(
            clamped.conversion.value.value_type_step,
            Some(ValueTypeStep::Narrowed)
        );
        assert!(matches!(
            clamped.conversion.value.domain_fit,
            Some(ResolvedDomainFit::Clamp { .. })
        ));
        let wrap = Conversion {
            domain_fit: Some(DomainFit::Wrap),
            ..Conversion::default()
        };
        let wrapped = conversion_into(&number_into_level(Some(wrap)), "takes level");
        assert!(matches!(
            wrapped.conversion.value.domain_fit,
            Some(ResolvedDomainFit::Wrap { .. })
        ));
    }

    /// A choice stored for other types - the wire once came from a
    /// Normalized - is no longer offered: the default replaces it, with a
    /// warning.
    #[test]
    fn a_stale_choice_falls_back_to_the_default_with_a_warning() {
        let remap = Conversion {
            wire_reading: Some(WireReading::NormalizedToNumber(NormalizedToNumber::AsIs)),
            ..Conversion::default()
        };
        let previewed = number_into_level(Some(remap));
        let (_, warnings) = compile_with_warnings(&previewed, &number_scenes()).unwrap();
        assert_eq!(warnings.len(), 1);
        let clamped = conversion_into(&previewed, "takes level");
        assert!(matches!(
            clamped.conversion.value.domain_fit,
            Some(ResolvedDomainFit::Clamp { .. })
        ));
    }

    /// An image into a number is no conversion but an operation: refused,
    /// naming the UiNodes that would bridge it.
    #[test]
    fn a_refused_wire_errs_with_its_quick_fixes() {
        let mut scenes = number_scenes();
        let generator =
            IsfSource::read_beside(Path::new("nowhere"), "generator.fs", GENERATOR).unwrap();
        scenes.insert_keeping_compiles(Scene::from_source(
            GENERATOR_ID,
            "generator.fs",
            SceneHashes::of_whole_source(0),
            generator,
        ));
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(GENERATOR_ID, "generator"),
                    ui_node(TAKES_NUMBER_ID, "takes number"),
                ],
                connections: vec![wire(0, 1, "x")],
            },
            shown: UiNodeIndex(1),
        };
        let Err(error) = build_preview(&previewed, &scenes) else {
            panic!("an image does not plug into a number");
        };
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    /// Each member of a split input takes the wire into it, from two
    /// producers.
    #[test]
    fn a_split_input_is_composed_from_the_wires_into_its_members() {
        let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
        takes_pair.split_inputs.insert(path("pair"));
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(PAIR_ID, "pair"),
                    takes_pair,
                ],
                connections: vec![
                    connection(0, "n", 2, "pair.a"),
                    connection(1, "pair.b", 2, "pair.b"),
                ],
            },
            shown: UiNodeIndex(2),
        };
        let (_, calls) = calls(&previewed).unwrap();
        let (five, _) = calls["five"];
        let (pair, _) = calls["pair"];
        assert_eq!(
            arguments(&calls["takes pair"].1),
            [output_of(five, 0), output_of(pair, 1)]
        );
    }

    /// The rest supplies the members left unwired; the one wired
    /// overrides the rest's.
    #[test]
    fn the_rest_supplies_the_members_left_unwired() {
        let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
        takes_pair.split_inputs.insert(path("pair"));
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(PAIR_ID, "pair"),
                    takes_pair,
                ],
                connections: vec![
                    connection(0, "n", 2, "pair.a"),
                    connection(1, "pair", 2, "pair"),
                ],
            },
            shown: UiNodeIndex(2),
        };
        let (_, calls) = calls(&previewed).unwrap();
        let (five, _) = calls["five"];
        let (pair, _) = calls["pair"];
        assert_eq!(
            arguments(&calls["takes pair"].1),
            [output_of(five, 0), output_of(pair, 1)]
        );
    }

    /// A split input with nothing wired plugs each value member with an
    /// entry of its own.
    #[test]
    fn an_unwired_value_member_is_plugged_with_an_entry_of_its_own() {
        let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
        takes_pair.split_inputs.insert(path("pair"));
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![takes_pair],
                connections: Vec::new(),
            },
            shown: UiNodeIndex(0),
        };
        let (function, calls) = calls(&previewed).unwrap();
        let arguments = arguments(&calls["takes pair"].1);
        assert!(
            arguments
                .iter()
                .all(|argument| matches!(argument, Operand::Stored(_)))
        );
        let slots: Vec<String> = function
            .code
            .stored_reads
            .iter()
            .filter_map(|read| match &read.key {
                ValueKey::UnwiredNodeInput { slot, .. } => Some(slot.to_string()),
                ValueKey::Shared(_) | ValueKey::BuiltIn(_) => None,
            })
            .collect();
        assert_eq!(slots, ["pair.a", "pair.b"]);
    }

    /// A wire into a member of an input composes it, split or not: the
    /// member left unwired is plugged.
    #[test]
    fn a_wire_into_a_member_composes_its_input() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(TAKES_PAIR_ID, "takes pair"),
                ],
                connections: vec![connection(0, "n", 1, "pair.a")],
            },
            shown: UiNodeIndex(1),
        };
        let (_, calls) = calls(&previewed).unwrap();
        let (five, _) = calls["five"];
        assert_eq!(arguments(&calls["takes pair"].1)[0], output_of(five, 0));
    }

    /// A member split again is composed alike, at any depth: its own
    /// rest supplies its members left unwired.
    #[test]
    fn a_member_split_again_is_composed_from_its_own_members() {
        let mut takes_nested = ui_node(TAKES_NESTED_ID, "takes nested");
        takes_nested.split_inputs.insert(path("nested"));
        takes_nested.split_inputs.insert(path("nested.pair"));
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(PAIR_ID, "pair"),
                    takes_nested,
                ],
                connections: vec![
                    connection(0, "n", 2, "nested.pair.a"),
                    connection(1, "pair", 2, "nested.pair"),
                    connection(0, "n", 2, "nested.c"),
                ],
            },
            shown: UiNodeIndex(2),
        };
        let (_, calls) = calls(&previewed).unwrap();
        let (five, _) = calls["five"];
        let (pair, _) = calls["pair"];
        assert_eq!(
            arguments(&calls["takes nested"].1),
            [output_of(five, 0), output_of(pair, 1), output_of(five, 0)]
        );
    }

    /// A split kept from before the scene lost the input, or made it
    /// a leaf, splits nothing: the UiNode still compiles.
    #[test]
    fn a_split_of_an_input_the_scene_no_longer_has_is_ignored() {
        let mut takes_number = ui_node(TAKES_NUMBER_ID, "takes number");
        takes_number.split_inputs.insert(path("gone"));
        takes_number.split_inputs.insert(path("x"));
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![takes_number],
                connections: Vec::new(),
            },
            shown: UiNodeIndex(0),
        };
        calls(&previewed).unwrap();
    }

    /// A wire into a member the input does not have is the user's to
    /// fix, as one into an input the UiNode does not have is.
    #[test]
    fn a_wire_into_a_missing_member_is_an_error() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(TAKES_PAIR_ID, "takes pair"),
                ],
                connections: vec![connection(0, "n", 1, "pair.c")],
            },
            shown: UiNodeIndex(1),
        };
        assert!(calls(&previewed).is_err());
    }

    /// Graphs as scenes: their Input and Output UiNodes are their
    /// interface, and a graph places another.
    mod graph_scenes {
        use super::*;
        use crate::{
            GRAPH_UI_NODE_PIN, GraphScene, InheritedInputDeclaration, InputDeclaration,
            OutputDeclaration, ValueDeclaration, graph_interface,
        };
        use slots::prelude::{FrequencyValue, NumberValue, Value};
        use slots::{BoundTypes, ClockRole, EditingSpec, InheritedRole};

        const CHILD_ID: SceneId = SceneId::from_raw(30);
        const PREDICATE_ID: SceneId = SceneId::from_raw(31);
        const FILTER_ID: SceneId = SceneId::from_raw(32);
        const X_GREATER_THAN_Y_ID: SceneId = SceneId::from_raw(33);

        fn number_input(label: &str, id: &str) -> UiNode {
            let input = InputDeclaration {
                id: super::id(id),
                label: label.to_owned(),
                slot_type: SlotType::single(ValueType::Number),
                editing_spec: EditingSpec::default(),
                archetype_part: None,
            };
            ui_node_of(UiNodeKind::Input(input), &format!("{label} input"))
        }

        fn output(label: &str, value_type: ValueType) -> UiNode {
            let output = OutputDeclaration {
                id: super::id(label),
                label: label.to_owned(),
                slot_type: SlotType::single(value_type),
                archetype_part: None,
            };
            ui_node_of(UiNodeKind::Output(output), &format!("{label} output"))
        }

        /// A wire from the one pin of an Input UiNode, or into that of an
        /// Output UiNode.
        fn from_input(from: usize, to: usize, input: &str) -> UiConnection {
            connection(from, GRAPH_UI_NODE_PIN, to, input)
        }

        fn into_output(from: usize, output: &str, to: usize) -> UiConnection {
            connection(from, output, to, GRAPH_UI_NODE_PIN)
        }

        /// Takes a number `x`, which it gives on as `out`, through
        /// Takes number.
        fn child_graph() -> UiGraph {
            UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    number_input("x", "x"),
                    ui_node(TAKES_NUMBER_ID, "takes number"),
                    output("out", ValueType::Number),
                ],
                connections: vec![from_input(0, 1, "x"), into_output(1, "out", 2)],
            }
        }

        fn with_scene(mut scenes: Scenes, id: SceneId, graph: UiGraph) -> Scenes {
            let scene = GraphScene::new(graph, scenes.clone());
            scenes.insert_keeping_compiles(Scene::from_source(
                id,
                "graph scene",
                SceneHashes::of_whole_source(0),
                scene,
            ));
            scenes
        }

        /// An Input's default and soft range re-derive the interface and
        /// compile nothing again; its label recompiles.
        #[test]
        fn only_a_compiled_field_moves_the_compile_hash() {
            let graph = child_graph();
            let edited = |edit: &dyn Fn(&mut UiNode, &mut InputDeclaration)| {
                let mut graph = child_graph();
                let node = &mut graph.nodes[0];
                let UiNodeKind::Input(mut input) = node.kind.clone() else {
                    panic!("the first UiNode of the child graph is its Input");
                };
                edit(node, &mut input);
                node.kind = UiNodeKind::Input(input);
                graph
            };
            let interface_only_edits = [
                edited(&|node, _| {
                    node.input_default = Some(Value::Number(NumberValue(2.0)));
                }),
                edited(&|_, input| {
                    input.editing_spec = EditingSpec::of_soft_range(-1.0, 1.0);
                }),
            ];
            for edited in interface_only_edits {
                assert_eq!(edited.compile_hash(), graph.compile_hash());
                assert_ne!(edited.interface_only_hash(), graph.interface_only_hash());
            }

            let relabelled = edited(&|_, input| input.label = "renamed".to_owned());
            assert_ne!(relabelled.compile_hash(), graph.compile_hash());
        }

        /// Its inputs and outputs, each sorted by label, keep their ids
        /// when relabelled: a parent's wires name them by those.
        #[test]
        fn a_graph_declares_its_input_and_output_ui_nodes_sorted_by_label() {
            let mut graph = UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    number_input("speed", "speed"),
                    ui_node(FIVE_ID, "five"),
                    number_input("amount", "amount"),
                    output("out", ValueType::Number),
                ],
                connections: Vec::new(),
            };
            let ids = |graph: &UiGraph| -> Vec<String> {
                graph_interface(graph, &number_scenes())
                    .unwrap()
                    .inputs
                    .iter()
                    .map(|input| input.contract.id.to_string())
                    .collect()
            };
            assert_eq!(ids(&graph), ["amount", "speed"]);
            let UiNodeKind::Input(speed) = &mut graph.nodes[0].kind else {
                panic!("the first UiNode is an Input");
            };
            speed.label = "a speed".to_owned();
            assert_eq!(ids(&graph), ["speed", "amount"]);
            let interface = graph_interface(&graph, &number_scenes()).unwrap();
            assert_eq!(interface.inputs[0].label(), "a speed");
            assert_eq!(interface.outputs[0].contract.id.as_str(), "out");
        }

        /// Placed in another graph, the child is called with what is
        /// wired into its input, which its Input UiNode gives on.
        #[test]
        fn a_graph_placed_in_another_compiles_and_its_input_reaches_the_child() {
            let scenes = with_scene(number_scenes(), CHILD_ID, child_graph());
            let parent = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![ui_node(FIVE_ID, "five"), ui_node(CHILD_ID, "child")],
                    connections: vec![connection(0, "n", 1, "x")],
                },
                shown: UiNodeIndex(1),
            };
            let executable = compile_against(&parent, &scenes).unwrap();
            let function = executable.entry_function();
            let call_labelled = |function: &DataFunction, label: &str| {
                function
                    .code
                    .operations
                    .iter()
                    .enumerate()
                    .find_map(|(index, operation)| match operation {
                        Operation::Call(call) if function.label(OpIndex(index)) == Some(label) => {
                            Some((OpIndex(index), call.clone()))
                        }
                        _ => None,
                    })
                    .unwrap()
            };
            let (five, _) = call_labelled(function, "five");
            let (_, child) = call_labelled(function, "child");
            assert_eq!(arguments(&child), [output_of(five, 0)]);

            let compiled = scenes
                .get(CHILD_ID)
                .unwrap()
                .callee_for(&BoundSlots::default())
                .unwrap();
            let child_executable = &compiled.compiled().unwrap().executable;
            let (_, takes_number) =
                call_labelled(child_executable.entry_function(), "takes number");
            assert_eq!(arguments(&takes_number), [Operand::Parameter(0)]);
        }

        /// Built as a scene, an Output UiNode nothing is wired into is the
        /// user's to fix, on it.
        #[test]
        fn an_output_with_nothing_wired_into_it_is_an_error_on_its_ui_node() {
            let graph = UiGraph {
                scene: GRAPH_ID,
                nodes: vec![number_input("x", "x"), output("out", ValueType::Number)],
                connections: Vec::new(),
            };
            let interface = graph_interface(&graph, &number_scenes()).unwrap();
            let error =
                build_scene_graph(&graph, &number_scenes(), &interface, &BoundSlots::default())
                    .unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User);
            assert_eq!(error.find::<NodeId>(), Some(&graph.nodes[1].id));
        }

        const PNG_ID: SceneId = SceneId::from_raw(34);
        const HDR_ID: SceneId = SceneId::from_raw(35);

        /// [`scenes`], and a PNG and an HDR file, never read: a compile
        /// only names their paths.
        fn image_scenes() -> Scenes {
            let mut scenes = scenes();
            for (id, file) in [(PNG_ID, "photo.png"), (HDR_ID, "sky.hdr")] {
                let source = image_file::ImageSource {
                    image: scene_format::FileOnDisk {
                        path: file.into(),
                        content_hash: None,
                    },
                };
                scenes.insert_keeping_compiles(Scene::from_source(
                    id,
                    file,
                    SceneHashes::of_whole_source(0),
                    source,
                ));
            }
            scenes
        }

        fn image_output() -> UiNode {
            let output = OutputDeclaration {
                id: super::id("image"),
                label: "image".to_owned(),
                slot_type: SlotType::RADIANCE_IMAGE,
                archetype_part: None,
            };
            ui_node_of(UiNodeKind::Output(output), "image output")
        }

        fn image_input() -> UiNode {
            let input = InputDeclaration {
                id: super::id("source"),
                label: "source".to_owned(),
                slot_type: SlotType::RADIANCE_IMAGE,
                editing_spec: EditingSpec::default(),
                archetype_part: None,
            };
            ui_node_of(UiNodeKind::Input(input), "source input")
        }

        /// The ValueType of the one output of the graph scene `id` of `scenes`,
        /// at a placement wiring an image of `wired` into its image input.
        fn output_value_type(scenes: &Scenes, id: SceneId, wired: ValueType) -> ValueType {
            let interface = scenes.interface(id).unwrap();
            let bound_types = interface
                .bind(|_| Some(SlotType::Leaf(slots::LeafType::image(wired))))
                .unwrap();
            let bound = interface.outputs[0]
                .contract
                .bound_type(&bound_types)
                .unwrap();
            *bound.as_leaf().unwrap().value_type()
        }

        /// A graph showing a PNG, or an ISF, gives a `Color`, one showing an
        /// HDR file `Radiance`, whatever it is placed with; one showing what
        /// its image input received, through an ISF reading it whole or as
        /// it is, the ValueType it is placed with or the ISF's.
        #[test]
        fn a_graph_s_image_output_gives_the_colour_kind_wired_into_its_output_ui_node() {
            let showing = |producer: UiNode, from_input: bool| {
                let mut nodes = vec![producer, image_output()];
                let mut connections = vec![wire(0, 1, GRAPH_UI_NODE_PIN)];
                if from_input {
                    nodes.push(image_input());
                    connections = vec![from_input_into(2, 0), into_output(0, "image", 1)];
                }
                let graph = UiGraph {
                    scene: GRAPH_ID,
                    nodes,
                    connections,
                };
                with_scene(image_scenes(), CHILD_ID, graph)
            };
            for (case, scenes, placed_with_color, placed_with_radiance) in [
                (
                    "a PNG",
                    showing(ui_node(PNG_ID, "photo"), false),
                    ValueType::Color,
                    ValueType::Color,
                ),
                (
                    "an HDR file",
                    showing(ui_node(HDR_ID, "sky"), false),
                    ValueType::Radiance,
                    ValueType::Radiance,
                ),
                (
                    "an ISF of its input",
                    showing(ui_node(POST_ID, "post"), true),
                    ValueType::Color,
                    ValueType::Color,
                ),
            ] {
                assert_eq!(
                    output_value_type(&scenes, CHILD_ID, ValueType::Color),
                    placed_with_color,
                    "{case}"
                );
                assert_eq!(
                    output_value_type(&scenes, CHILD_ID, ValueType::Radiance),
                    placed_with_radiance,
                    "{case}"
                );
            }
            let passing_through = UiGraph {
                scene: GRAPH_ID,
                nodes: vec![image_input(), image_output()],
                connections: vec![from_input(0, 1, GRAPH_UI_NODE_PIN)],
            };
            let scenes = with_scene(image_scenes(), CHILD_ID, passing_through);
            assert_eq!(
                output_value_type(&scenes, CHILD_ID, ValueType::Color),
                ValueType::Color
            );
            assert_eq!(
                output_value_type(&scenes, CHILD_ID, ValueType::Radiance),
                ValueType::Radiance
            );
        }

        /// A graph's image input takes an image in the encoding it arrives
        /// in: an 8-bit PNG enters as it is, not converted to a float.
        #[test]
        fn a_graph_s_image_input_takes_an_8_bit_image_as_it_arrives() {
            let passing_through = UiGraph {
                scene: GRAPH_ID,
                nodes: vec![image_input(), image_output()],
                connections: vec![from_input(0, 1, GRAPH_UI_NODE_PIN)],
            };
            let scenes = with_scene(image_scenes(), CHILD_ID, passing_through);
            let interface = scenes.interface(CHILD_ID).unwrap();
            let bound_types = interface
                .bind(|_| Some(SlotType::Leaf(slots::LeafType::image(ValueType::Color))))
                .unwrap();
            let accepts = interface.inputs[0]
                .contract
                .bound_leaf_accepts(&bound_types)
                .unwrap();
            let png = slots::Encoding::color(
                slots::ColorSpace::Srgb,
                slots::AlphaEncoding::Straight,
                slots::ColorStorage::U8,
            )
            .unwrap();
            let listed = accepts[0].1.listed(&ValueType::Color).unwrap();
            assert!(listed.contains(&png), "{listed:?}");
        }

        /// A wire from the image Input at `from` into the image input of
        /// the ISF at `to`.
        fn from_input_into(from: usize, to: usize) -> UiConnection {
            from_input(from, to, "input_image")
        }

        /// How the root shows `Radiance` as a `Color` when it fits the
        /// output of `previewed`: `None` when it shows no `Radiance`.
        fn root_shows_radiance_as(
            previewed: &Previewed,
            scenes: &Scenes,
        ) -> Option<slots::RadianceToColor> {
            let executable = compile_against(previewed, scenes).unwrap();
            let entry = executable.entry_function();
            (entry.code.operations.iter().enumerate())
                .find_map(|(index, operation)| match operation {
                    Operation::ConvertImage(convert)
                        if entry.label(OpIndex(index)) == Some("Fit to the render size") =>
                    {
                        Some(convert.losses.radiance)
                    }
                    _ => None,
                })
                .unwrap()
        }

        /// Placed in a root, a graph showing a PNG is shown as it is, one
        /// showing an HDR file tonemapped: the root decides it from the
        /// ValueType the graph declares.
        #[test]
        fn a_placed_graph_scene_is_tonemapped_at_the_root_only_when_it_gives_radiance() {
            for (case, image, tonemapped) in
                [("a PNG", PNG_ID, false), ("an HDR file", HDR_ID, true)]
            {
                let child = UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![ui_node(image, "image"), image_output()],
                    connections: vec![wire(0, 1, GRAPH_UI_NODE_PIN)],
                };
                let scenes = with_scene(image_scenes(), CHILD_ID, child);
                let root = Previewed {
                    graph: UiGraph {
                        scene: GRAPH_ID,
                        nodes: vec![ui_node(CHILD_ID, "child")],
                        connections: Vec::new(),
                    },
                    shown: UiNodeIndex(0),
                };
                assert_eq!(
                    root_shows_radiance_as(&root, &scenes).is_some(),
                    tonemapped,
                    "{case}"
                );
            }
        }

        fn number_value(label: &str) -> UiNode {
            let value = ValueDeclaration {
                label: label.to_owned(),
                slot_type: SlotType::single(ValueType::Number),
                editing_spec: EditingSpec::default(),
            };
            ui_node_of(UiNodeKind::Value(value), &format!("{label} value"))
        }

        fn time_input() -> UiNode {
            let input = InheritedInputDeclaration {
                role: InheritedRole::Clock(ClockRole::CurrentTime),
            };
            ui_node_of(UiNodeKind::InheritedInput(input), "time input")
        }

        /// A Value UiNode is read through the entry of the value store
        /// of its input holding the value, as an unwired input is, at its
        /// type's default until the app writes it: the value is in no
        /// UiNode's kind, so editing it recompiles nothing.
        #[test]
        fn a_value_is_read_through_the_entry_of_its_own_input() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![number_value("speed"), ui_node(TAKES_NUMBER_ID, "takes")],
                    connections: vec![from_input(0, 1, "x")],
                },
                shown: UiNodeIndex(1),
            };
            let executable = compile_against(&previewed, &number_scenes()).unwrap();
            let key = own_ui_node_value_key(GRAPH_ID, previewed.graph.nodes[0].id);
            assert_eq!(
                key,
                ValueKey::UnwiredNodeInput {
                    scene: GRAPH_ID,
                    node: previewed.graph.nodes[0].id,
                    slot: SlotPath::of_slot(crate::value_input_id()),
                }
            );
            let reads = executable.stored_reads().unwrap();
            let read = reads.iter().find(|read| read.key == key).unwrap();
            assert_eq!(read.declaration.default, Value::Number(NumberValue(0.0)));
        }

        /// No wire feeds a Value's value: a document holding one anyway
        /// (a peer's merge, a script) does not build.
        #[test]
        fn a_wire_into_a_value_s_own_input_is_an_error() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        number_value("speed"),
                        number_value("into"),
                        ui_node(TAKES_NUMBER_ID, "takes"),
                    ],
                    connections: vec![
                        connection(0, GRAPH_UI_NODE_PIN, 1, crate::VALUE_INPUT),
                        from_input(1, 2, "x"),
                    ],
                },
                shown: UiNodeIndex(2),
            };
            let error = compile_against(&previewed, &number_scenes()).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User);
        }

        /// Reads the time the graph is called with, which it gives as
        /// `now`.
        fn clock_graph() -> UiGraph {
            UiGraph {
                scene: GRAPH_ID,
                nodes: vec![time_input(), output("now", ValueType::TimePoint)],
                connections: vec![into_output(0, GRAPH_UI_NODE_PIN, 1)],
            }
        }

        /// A Time Input UiNode adds the time to its graph's inputs,
        /// which a graph placing it forwards from its own caller: the
        /// root reads it from the driver.
        #[test]
        fn a_time_input_reads_the_time_forwarded_from_the_graph_placing_it() {
            let scenes = with_scene(number_scenes(), CHILD_ID, clock_graph());
            let interface = scenes.interface(CHILD_ID).unwrap();
            let current_time = InheritedRole::Clock(ClockRole::CurrentTime);
            assert!(interface.inputs.iter().any(|input| {
                input.contract.role == Some(slots::Role::Inherited(current_time.clone()))
            }));

            let parent = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![ui_node(CHILD_ID, "child")],
                    connections: Vec::new(),
                },
                shown: UiNodeIndex(0),
            };
            let executable = compile_against(&parent, &scenes).unwrap();
            let parameters = &executable.entry_function().code.parameters;
            assert!(parameters.values().any(|parameter| {
                parameter.role == Some(slots::Role::Inherited(current_time.clone()))
            }));
        }

        /// The inherited inputs a graph declares are those its lowering
        /// reads, whatever reads them - a Time Input, a placed scene's
        /// role input or its image input left unwired, a UiNode at a rate
        /// of its own - and only for what its Output depends on.
        #[test]
        fn a_graph_declares_each_inherited_input_its_lowering_reads() {
            let image_output = || {
                let output = OutputDeclaration {
                    id: super::id("image"),
                    label: "image".to_owned(),
                    slot_type: SlotType::RADIANCE_IMAGE,
                    archetype_part: None,
                };
                ui_node_of(UiNodeKind::Output(output), "image output")
            };
            let at_fixed_rate = || {
                let mut node = ui_node(GENERATOR_ID, "generator");
                node.update_rate = UpdateRate::Fixed {
                    rate: FrequencyValue(10.0),
                    max_ticks_per_frame: None,
                };
                node
            };
            let at_a_min_rate = || {
                let mut node = ui_node(GENERATOR_ID, "generator");
                node.update_rate = UpdateRate::Min {
                    rate: FrequencyValue(240.0),
                    max_substeps_per_frame: None,
                };
                node
            };
            let time = InheritedRole::Clock(ClockRole::CurrentTime);
            let cases = [
                (
                    "a Time Input",
                    vec![time_input(), output("now", ValueType::TimePoint)],
                    vec![into_output(0, GRAPH_UI_NODE_PIN, 1)],
                    vec![time.clone()],
                ),
                (
                    "a scene reading the time, its image input unwired",
                    vec![ui_node(TRAIL_ID, "trail"), image_output()],
                    vec![into_output(0, "image", 1)],
                    vec![time.clone(), InheritedRole::render_size()],
                ),
                (
                    "a scene at a fixed rate",
                    vec![at_fixed_rate(), image_output()],
                    vec![into_output(0, "image", 1)],
                    vec![
                        time.clone(),
                        InheritedRole::Clock(ClockRole::TimeJump),
                        InheritedRole::render_size(),
                    ],
                ),
                (
                    "a scene every frame, at a minimum rate",
                    vec![at_a_min_rate(), image_output()],
                    vec![into_output(0, "image", 1)],
                    vec![
                        time.clone(),
                        InheritedRole::Clock(ClockRole::FrameDelta),
                        InheritedRole::Clock(ClockRole::FrameRate),
                        InheritedRole::Clock(ClockRole::TimeJump),
                        InheritedRole::render_size(),
                    ],
                ),
                (
                    "a Time Input no Output depends on",
                    vec![
                        time_input(),
                        ui_node(GENERATOR_ID, "generator"),
                        image_output(),
                    ],
                    vec![into_output(1, "image", 2)],
                    vec![InheritedRole::render_size()],
                ),
            ];
            for (case, nodes, connections, mut expected) in cases {
                let graph = UiGraph {
                    scene: GRAPH_ID,
                    nodes,
                    connections,
                };
                let interface = graph_interface(&graph, &scenes()).unwrap();
                let mut declared: Vec<InheritedRole> = interface
                    .inputs
                    .iter()
                    .filter_map(|input| input.contract.role.as_ref()?.inherited().cloned())
                    .collect();
                declared.sort_by_key(InheritedRole::slot_id);
                expected.sort_by_key(InheritedRole::slot_id);
                assert_eq!(declared, expected, "{case}");
                build_scene_graph(&graph, &scenes(), &interface, &BoundSlots::default())
                    .unwrap_or_else(|error| panic!("{case}: {error}"));
            }
        }

        /// A role the lowering reads that the interface leaves out would
        /// make each call pass one argument too few: our bug, said so.
        #[test]
        fn a_role_read_but_not_declared_is_an_internal_error() {
            let mut graph = HirGraph::new();
            graph.role_parameter(&InheritedRole::CurrentDate);
            let interface = Interface {
                inputs: Vec::new(),
                outputs: Vec::new(),
                functions: Vec::new(),
            };
            let error = verify_reads_only_declared_roles(&graph, &interface).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::Internal);
        }

        /// A wire into the pin of an inherited input overrides it: the
        /// graph placing the scene no longer inherits it.
        #[test]
        fn a_wired_inherited_input_is_not_forwarded() {
            let scenes = with_scene(number_scenes(), CHILD_ID, clock_graph());
            let now = ValueDeclaration {
                label: "now".to_owned(),
                slot_type: SlotType::single(ValueType::TimePoint),
                editing_spec: EditingSpec::default(),
            };
            let current_time = InheritedRole::Clock(ClockRole::CurrentTime);
            let parent = UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node_of(UiNodeKind::Value(now), "now"),
                    ui_node(CHILD_ID, "child"),
                ],
                connections: vec![from_input(0, 1, current_time.slot_id().as_str())],
            };
            let interface = graph_interface(&parent, &scenes).unwrap();
            assert!(interface.inputs.is_empty());
            compile_against(
                &Previewed {
                    graph: parent,
                    shown: UiNodeIndex(1),
                },
                &scenes,
            )
            .unwrap();
        }

        /// Whether a row's `x` is greater than itself: a predicate a
        /// Filter of a Table holding a number `x` picks.
        fn predicate_graph() -> UiGraph {
            UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    number_input("x", "x"),
                    ui_node(X_GREATER_THAN_Y_ID, "x greater than y"),
                    output("keep", ValueType::Bool),
                ],
                connections: vec![
                    from_input(0, 1, "x"),
                    from_input(0, 1, "y"),
                    into_output(1, "passes", 2),
                ],
            }
        }

        /// A graph of number inputs giving a Bool fits a Filter's
        /// predicate, and the Filter calls it on each row.
        #[test]
        fn a_graph_giving_a_bool_is_a_filters_predicate() {
            let mut scenes = number_scenes();
            for (id, built_in) in [
                (FILTER_ID, "table.filter"),
                (X_GREATER_THAN_Y_ID, "test.x_greater_than_y"),
            ] {
                let source = crate::BuiltInSource {
                    id: built_in.to_owned(),
                };
                scenes.insert_keeping_compiles(Scene::from_source(
                    id,
                    built_in,
                    SceneHashes::of_whole_source(0),
                    source,
                ));
            }
            let scenes = with_scene(scenes, PREDICATE_ID, predicate_graph());

            let predicate = scenes.interface(PREDICATE_ID).unwrap();
            let filter = scenes.interface(FILTER_ID).unwrap();
            let rows = scenes.interface(ROWS_ID).unwrap().outputs[0]
                .contract
                .slot_type();
            let bound = BoundTypes::binding(id("table"), rows);
            filter.functions[0]
                .constraint
                .fit(predicate, &bound)
                .unwrap();

            let mut filter_node = PlacedScene::new(FILTER_ID);
            filter_node.picks.insert(id("predicate"), PREDICATE_ID);
            let filtered = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node_of(UiNodeKind::Scene(filter_node), "filter"),
                    ],
                    connections: vec![connection(0, "rows", 1, "table")],
                },
                shown: UiNodeIndex(1),
            };
            compile_against(&filtered, &scenes).unwrap();
        }
    }
}

/// Bricks, placed inlined: each a ValueFunction spliced into the shader of what reads it.
mod bricks {
    use super::*;
    use crate::{BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration};
    use compiler::SharedModuleResolver;
    use runtime::operations::prelude::Operation;
    use std::collections::BTreeMap;

    const DISK_ID: SceneId = SceneId::from_raw(30);
    const OUTLINE_ID: SceneId = SceneId::from_raw(31);

    const DISK: &str = r#"
```json5
{
    inputs: [{id: "radius", type: "Number", default: 0.5}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}, role: "generator.output"}],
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
        {id: "shape", type: "SignedDistance", role: "modifier.input"},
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
    fn brick_scene(id: SceneId, name: &str, text: &str) -> Scene {
        let source = BrickText {
            text: text.to_owned(),
        }
        .with_modules(SharedModuleResolver::none());
        Scene::from_source(id, name, SceneHashes::of_whole_source(0), source)
    }

    /// [`brick_scenes`], the Outline's unwired shape input placing `default`.
    fn brick_scenes_with_outline_default(default: SceneId) -> Scenes {
        let mut scenes = brick_scenes();
        let defaults = BTreeMap::from([(SlotId::new("shape").unwrap(), default)]);
        scenes.insert_keeping_compiles(
            brick_scene(OUTLINE_ID, "Outline", OUTLINE).resolving_defaults_to(defaults),
        );
        scenes
    }

    /// Whether the entry function calls a scene.
    fn calls_a_scene(executable: &Executable) -> bool {
        (executable.entry_function().code.operations.iter())
            .any(|operation| matches!(operation, Operation::Call(_)))
    }

    /// A shape wired into a Brick reading one is spliced into its code; each unwired value
    /// input is read from the value store, a uniform: editing it never recompiles.
    #[test]
    fn a_shape_into_a_brick_reading_one_is_inlined() {
        let (disk, outline) = (ui_node(DISK_ID, "disk"), ui_node(OUTLINE_ID, "outline"));
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![disk.clone(), outline.clone()],
                connections: vec![connection(0, "main", 1, "shape")],
            },
            shown: UiNodeIndex(1),
        };
        let executable = compile_against(&previewed, &brick_scenes()).unwrap();
        assert!(!calls_a_scene(&executable));
        let mut read = unwired_inputs_read(&executable);
        read.sort();
        let mut expected = vec![
            (disk.id, "radius".to_owned()),
            (outline.id, "thickness".to_owned()),
        ];
        expected.sort();
        assert_eq!(read, expected);
    }

    /// An unwired role input of a shape places its type's default, the project's copy of the Disk,
    /// lifted into it, which no UiNode shows: its radius is no value the user edits, only the
    /// Outline's thickness is. A project holding no copy of it is told so.
    #[test]
    fn an_unwired_shape_input_places_the_projects_copy_of_its_default() {
        let outline = ui_node(OUTLINE_ID, "outline");
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![outline.clone()],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        assert!(compile_against(&previewed, &brick_scenes()).is_err());
        let scenes = brick_scenes_with_outline_default(DISK_ID);
        let executable = compile_against(&previewed, &scenes).unwrap();
        assert!(!calls_a_scene(&executable));
        assert_eq!(
            unwired_inputs_read(&executable),
            [(outline.id, "thickness".to_owned())]
        );
    }

    /// A default whose own default is itself is refused, rather than placed forever.
    #[test]
    fn a_default_function_placing_itself_is_refused() {
        let scenes = brick_scenes_with_outline_default(OUTLINE_ID);
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(OUTLINE_ID, "outline")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        assert!(compile_against(&previewed, &scenes).is_err());
    }

    /// An ISF reads a stored image: the shape is baked into one, drawn as a colour.
    #[test]
    fn a_shape_into_an_isf_image_input_is_baked() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(DISK_ID, "disk"), ui_node(POST_ID, "post")],
                connections: vec![connection(0, "main", 1, "input_image")],
            },
            shown: UiNodeIndex(1),
        };
        compile_against(&previewed, &brick_scenes()).unwrap();
    }

    /// A graph's output crosses into its caller: a shape wired into an image Output is baked.
    #[test]
    fn a_shape_into_an_image_output_is_baked() {
        let output = OutputDeclaration {
            id: SlotId::new("image").unwrap(),
            label: "image".to_owned(),
            slot_type: SlotType::image(slots::ValueType::Color),
            archetype_part: None,
        };
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(DISK_ID, "disk"),
                    ui_node_of(UiNodeKind::Output(output), "image output"),
                ],
                connections: vec![connection(0, "main", 1, GRAPH_UI_NODE_PIN)],
            },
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
    outputs: [{id: "main", type: "Number"}],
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
    outputs: [{id: "main", type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}],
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
    inputs: [{id: "curve", type: {parameters: [{id: "position", type: "Position2D"}], returns: "Number"}}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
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
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(WHITE_ID, "white")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        compile_against(&previewed, &more_brick_scenes()).unwrap();
    }

    /// No shader computes a Brick computing a single value where an ISF's number is read: the
    /// wire is the user's to remove, as the canvas refuses it (`slots::plug`).
    #[test]
    fn a_brick_computing_a_single_value_into_an_input_of_data_is_refused() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(HALF_ID, "half"), ui_node(GENERATOR_ID, "generator")],
                connections: vec![connection(0, "main", 1, "amount")],
            },
            shown: UiNodeIndex(1),
        };
        let error = compile_against(&previewed, &more_brick_scenes()).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User, "{error}");
    }

    /// A function input whose type no function stands in for, left unwired, is the user's to
    /// wire: the error names it.
    #[test]
    fn an_unwired_function_input_no_function_stands_in_for_is_named() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(CURVE_ID, "curve")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        let error = compile_against(&previewed, &more_brick_scenes()).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User, "{error}");
        assert!(format!("{error:?}").contains("curve"), "{error:?}");
    }

    /// A Brick steps with what reads it: an update rate set on one is refused, not ignored.
    #[test]
    fn an_update_rate_on_a_brick_is_refused() {
        let mut disk = ui_node(DISK_ID, "disk");
        disk.update_rate = UpdateRate::Fixed {
            rate: FrequencyValue(10.0),
            max_ticks_per_frame: None,
        };
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![disk],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        let error = compile_against(&previewed, &more_brick_scenes()).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User, "{error}");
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
        let child = UiGraph {
            scene: CHILD_ID,
            nodes: vec![
                ui_node(DISK_ID, "disk"),
                ui_node_of(UiNodeKind::Output(output), "image output"),
            ],
            connections: vec![connection(0, "main", 1, GRAPH_UI_NODE_PIN)],
        };
        let mut scenes = more_brick_scenes();
        let child = crate::GraphScene::new(child, scenes.clone());
        scenes.insert_keeping_compiles(Scene::from_source(
            CHILD_ID,
            "child",
            SceneHashes::of_whole_source(0),
            child,
        ));
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(CHILD_ID, "child"), ui_node(POST_ID, "post")],
                connections: vec![wire(0, 1, "input_image")],
            },
            shown: UiNodeIndex(1),
        };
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
    outputs: [{id: "main", type: {parameters: [{id: "position", type: "Position2D"}], returns: "Number"}}],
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
        {id: "point", type: "Position2D", role: "modifier.input"},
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
    inputs: [{id: "curve", type: {parameters: [{id: "t", type: "Number"}], returns: "Number"}}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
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
    fn shown_last(nodes: Vec<UiNode>, connections: Vec<UiConnection>) -> Previewed {
        let shown = UiNodeIndex(nodes.len() - 1);
        Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes,
                connections,
            },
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

    /// A Rotate whose point nothing is wired into turns its default, an image.
    #[test]
    fn an_unwired_point_places_its_default_read_by_the_domain_rule() {
        let defaults = BTreeMap::from([(SlotId::new("point").unwrap(), DISK_ID)]);
        let mut scenes = lifting_scenes();
        scenes.insert_keeping_compiles(
            brick_scene(ROTATE_ID, "Rotate", ROTATE).resolving_defaults_to(defaults),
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
        let mut rotate = PlacedScene::new(ROTATE_ID);
        rotate.picks.insert(SlotId::new("point").unwrap(), DISK_ID);
        let picked = shown_last(
            vec![ui_node_of(UiNodeKind::Scene(rotate), "rotate")],
            vec![],
        );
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
        assert!(error.fixes().join(" ").contains("unplug `x`"), "{error:?}");
    }

    const BANDS_ID: SceneId = SceneId::from_raw(42);

    /// A disk whose distance is reshaped: reads a function of a distance.
    const BANDS: &str = r#"
```json5
{
    inputs: [{id: "profile", type: {parameters: [{id: "d", type: "SignedDistance"}], returns: "SignedDistance"}}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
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
    fn passing_a_brick_as_a_function_wins_over_its_role_default() {
        let defaults = BTreeMap::from([(SlotId::new("shape").unwrap(), DISK_ID)]);
        let mut scenes = lifting_scenes();
        scenes.insert_keeping_compiles(
            brick_scene(OUTLINE_ID, "Outline", OUTLINE).resolving_defaults_to(defaults),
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
            [(sine.id, "amplitude".to_owned()), (sine.id, "x".to_owned())]
        );
    }

    const SPOT_ID: SceneId = SceneId::from_raw(40);
    const ROUND_ID: SceneId = SceneId::from_raw(41);

    /// A disk whose radius is a `Normalized`: what a number wired into it is clamped into.
    const SPOT: &str = r#"
```json5
{
    inputs: [{id: "size", type: "Normalized", default: 0.5}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - size();
}
```
"#;

    /// A disk whose radius is a `Length`, never negative: a number wired into it is clamped at 0.
    const ROUND: &str = r#"
```json5
{
    inputs: [{id: "radius", type: "Length", default: 0.5}],
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - radius();
}
```
"#;

    /// [`lifting_scenes`], with [`SPOT`] and [`ROUND`].
    fn clamping_scenes() -> Scenes {
        let mut scenes = lifting_scenes();
        for (id, name, text) in [(SPOT_ID, "Spot", SPOT), (ROUND_ID, "Round", ROUND)] {
            scenes.insert_keeping_compiles(brick_scene(id, name, text));
        }
        scenes
    }

    /// A number a function computes - a constant, a noise lifted, a Sine of the time - wired into
    /// an input of a narrower range is fitted into it in the shader reading it, never converted
    /// as data, which holds no ValueFunction.
    #[test]
    fn a_number_function_into_a_narrower_input_is_fitted_in_its_shader() {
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
            let compiled = compile_against(&previewed, &clamping_scenes());
            assert!(compiled.is_ok(), "into '{input}': {:?}", compiled.err());
        }
    }
}
