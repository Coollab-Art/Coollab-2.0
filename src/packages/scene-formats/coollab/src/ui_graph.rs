//! The graph the user authored in the UI, in a form no UI framework appears in,
//! and its translation into a `DataGraph` for `compiler` to compile.
//!
//! The editor flattens its own node-graph widget into a [`UiGraph`]; everything
//! from there on - placing each node's scene as a call, wiring pins, deciding
//! what feeds the pins the user left alone - happens here, so it is testable
//! without a UI.

use compiler::data_graph::{DataGraph, DataNode};
use compiler::image::flat_color_image;
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_variables};
use runtime::operations::{AuthoredId, UpdateRate};
use scene_format::{CallableScenes, SceneId};
use slots::prelude::ColorValue;
use std::collections::HashMap;
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// Addresses a node within one [`UiGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodeIndex(pub usize);

/// One node the user placed on the canvas.
#[derive(Debug, Clone)]
pub struct UiNode {
    /// Distinguishes two placements of the same scene. It becomes the
    /// variable-ID scope of the pins left unwired, so two nodes sharing one
    /// produce colliding variable IDs - see `Node Identity.md`.
    pub instance_label: String,
    /// Which node it is, across every edit: what its scene's state is kept
    /// under.
    pub authored_id: AuthoredId,
    /// The scene it places.
    pub scene: SceneId,
    /// How often it steps its scene.
    pub update_rate: UpdateRate,
}

/// A wire, from a node's output to a named input pin of another.
#[derive(Debug, Clone)]
pub struct UiConnection {
    pub from: UiNodeIndex,
    pub to: UiNodeIndex,
    /// The input's *name*, never its position. An index breaks as soon as the
    /// scene gains a pin, silently re-pointing every wire after the
    /// insertion at the wrong target. Why not a stable pin id (yet):
    /// `173-Editor Graph Preview.md`.
    pub to_input: String,
}

#[derive(Debug, Clone)]
pub struct UiGraph {
    pub nodes: Vec<UiNode>,
    pub connections: Vec<UiConnection>,
    /// What the graph produces. Only the nodes upstream of it are compiled.
    pub root: UiNodeIndex,
}

/// Build the `DataGraph` for the sub-graph feeding `ui_graph.root`. Nodes the
/// root does not depend on are ignored rather than compiled and discarded.
///
/// Each node calls its scene, which compiles with the graph, the first time
/// a compile reaches it, and once for every compile against the same
/// `scenes`. Input pins the user left unwired are filled in here: image pins
/// with black, value pins with a blackboard variable the user can then drive.
/// Also what each node's scene loaded differently from what it asked for.
/// Every error and warning of a node, here or in the compile, carries the
/// node's `AuthoredId`, for a UI to point at it.
pub fn build_data_graph(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
) -> Result<(DataGraph, Vec<Error>)> {
    // Dependency-first, so a node's producers already have an address by the
    // time it is added: a `DataGraph` child may only reference earlier children.
    let order = upstream_of_root(ui_graph)?;

    let mut graph = DataGraph::new();
    let mut producers: HashMap<UiNodeIndex, OutputPin<TypedAtConstruction>> = HashMap::new();
    let mut warnings = Vec::new();
    for index in order {
        let at_node = |error: Error| match node_at(ui_graph, index) {
            Ok(node) => error
                .context(format!("the node '{}'", node.instance_label))
                .attach(node.authored_id),
            Err(_) => error.context("the node '?'"),
        };
        let node_warnings = add_node(ui_graph, scenes, &mut graph, &mut producers, index)
            .map_err(|error| at_node(error.context("building it")))?;
        warnings.extend(node_warnings.into_iter().map(at_node));
    }

    let root = producers
        .get(&ui_graph.root)
        .internal_context("the graph has no output node")?;
    graph.set_output(root.clone());
    Ok((graph, warnings))
}

/// One node into the graph, its inputs wired or filled in, and its scene's
/// interface warnings.
fn add_node(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    graph: &mut DataGraph,
    producers: &mut HashMap<UiNodeIndex, OutputPin<TypedAtConstruction>>,
    index: UiNodeIndex,
) -> Result<Vec<Error>> {
    let ui_node = node_at(ui_graph, index)?;
    let (mut node, warnings) = scenes
        .get(ui_node.scene)?
        .place(&ui_node.instance_label, ui_node.update_rate)?;
    node.placed_by = Some(ui_node.authored_id);

    for connection in ui_graph.connections.iter().filter(|c| c.to == index) {
        // No node name in these errors: `build_data_graph` adds it.
        let producer = producers
            .get(&connection.from)
            .internal_context("it is fed by a node that has not been built yet")?;
        node.input_pin(&connection.to_input)
            .with_context(|| format!("it has no input named '{}'", connection.to_input))
            .fix("its file no longer declares that input: move the wire to another input, or remove it")?
            .connect(producer.clone())
            .fix(format!(
                "remove the wire into '{}', or plug in an output of the type it expects",
                connection.to_input
            ))?;
    }

    // The roles it reads, `add_node` forwards to the graph's caller: the
    // driver, at the root.
    plug_unwired_image_inputs_with(graph, &mut node, |graph, _| {
        let size = graph.render_size();
        flat_color_image(graph, size, ColorValue::BLACK)
    })?;
    plug_unwired_value_inputs_with_variables(graph, &mut node)?;
    // TODO(Editor) a wire names no output of the node it leaves, so a scene
    // of several outputs cannot be placed: `output_pin` refuses it.
    producers.insert(index, graph.add_node(node).output_pin()?);
    Ok(warnings)
}

fn node_at(ui_graph: &UiGraph, index: UiNodeIndex) -> Result<&UiNode> {
    ui_graph
        .nodes
        .get(index.0)
        .with_internal_context(|| format!("no node at index {}", index.0))
}

/// The nodes `root` depends on, dependency-first (a post-order walk up the
/// wires). Errors on a cycle, which a `DataGraph` cannot express.
fn upstream_of_root(ui_graph: &UiGraph) -> Result<Vec<UiNodeIndex>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        InProgress,
        Done,
    }

    fn visit(
        ui_graph: &UiGraph,
        index: UiNodeIndex,
        marks: &mut HashMap<UiNodeIndex, Mark>,
        order: &mut Vec<UiNodeIndex>,
    ) -> Result<()> {
        match marks.get(&index) {
            Some(Mark::Done) => return Ok(()),
            Some(Mark::InProgress) => {
                let name = node_at(ui_graph, index).map_or("?", |node| &node.instance_label);
                return Err(
                    user_error!("the nodes form a cycle, passing through '{name}'")
                        .fix("remove one of the wires in the loop"),
                );
            }
            None => {}
        }
        node_at(ui_graph, index)?; // Reject a dangling index before recursing.
        marks.insert(index, Mark::InProgress);
        for connection in ui_graph.connections.iter().filter(|c| c.to == index) {
            visit(ui_graph, connection.from, marks, order)?;
        }
        marks.insert(index, Mark::Done);
        order.push(index);
        Ok(())
    }

    let mut order = Vec::new();
    visit(ui_graph, ui_graph.root, &mut HashMap::new(), &mut order)?;
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glsl_utils::NAGA_STACK_SIZE;
    use isf::IsfSource;
    use runtime::operations::Module;
    use scene_format::CallableScene;
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::sync::Arc;
    use tasks::{Config, Tasks};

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
    /// placements share its function and the variables it declares, and each
    /// keeps its own state, under its own call path.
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

    const GENERATOR_ID: SceneId = SceneId::from_raw(1);
    const POST_ID: SceneId = SceneId::from_raw(2);
    const MISSING_ID: SceneId = SceneId::from_raw(3);
    const TRAIL_ID: SceneId = SceneId::from_raw(4);
    const BROKEN_ID: SceneId = SceneId::from_raw(5);
    const READS_EARLY_ID: SceneId = SceneId::from_raw(6);

    /// What a project derives its scenes to, here ISFs.
    fn scenes() -> CallableScenes {
        let mut scenes = CallableScenes::new();
        for (id, name, fragment) in [
            (GENERATOR_ID, "generator.fs", GENERATOR),
            (POST_ID, "post.fs", POST_PROCESS),
            (TRAIL_ID, "trail.fs", TRAIL),
            (BROKEN_ID, "broken.fs", BROKEN),
            (READS_EARLY_ID, "reads_early.fs", READS_EARLY),
        ] {
            let isf = IsfSource::read_beside(Path::new("nowhere"), name, fragment).unwrap();
            scenes.insert(CallableScene::from_source(id, name, 0, isf));
        }
        scenes
    }

    fn ui_node(scene: SceneId, instance_label: &str) -> UiNode {
        UiNode {
            instance_label: instance_label.into(),
            authored_id: AuthoredId(utils::stable_hash(instance_label)),
            scene,
            update_rate: UpdateRate::EveryFrame,
        }
    }

    /// The graph is only worth anything if it reaches an executable module, so
    /// every case goes all the way through the compiler rather than inspecting
    /// the `DataGraph` (whose shape nobody depends on).
    fn compile(ui_graph: &UiGraph) -> Result<()> {
        compile_against(ui_graph, &scenes())?;
        Ok(())
    }

    fn compile_against(ui_graph: &UiGraph, scenes: &CallableScenes) -> Result<Module> {
        Ok(compile_with_warnings(ui_graph, scenes)?.0)
    }

    /// Built, then compiled as the app compiles it: in a task, on workers
    /// with the stack naga needs. Also the warnings of the build and of the
    /// compile.
    fn compile_with_warnings(
        ui_graph: &UiGraph,
        scenes: &CallableScenes,
    ) -> Result<(Module, Vec<Error>)> {
        let (graph, mut warnings) = build_data_graph(ui_graph, scenes)?;
        let tasks = Tasks::new(Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..Config::default()
        })?;
        let compiled = tasks.run_and_wait("compile", |task| async move {
            compiler::compile_root(Box::new(graph), &task).await
        });
        tasks.shutdown();
        let (module, compile_warnings) = compiled?;
        warnings.extend(compile_warnings);
        Ok((module, warnings))
    }

    #[test]
    fn single_generator_compiles() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(GENERATOR_ID, "generator")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        compile(&ui_graph).unwrap();
    }

    /// Two placements of one ISF share the variable-ID scope of their unwired
    /// pins unless their labels differ, and codegen rejects the collision. The
    /// editor gives each placed node its own label precisely to avoid this -
    /// see `Node Identity.md`.
    #[test]
    fn two_placements_of_the_same_scene_compile() {
        let ui_graph = UiGraph {
            nodes: vec![
                ui_node(GENERATOR_ID, "generator 1"),
                ui_node(POST_ID, "post"),
                ui_node(GENERATOR_ID, "generator 2"),
            ],
            connections: vec![UiConnection {
                from: UiNodeIndex(0),
                to: UiNodeIndex(1),
                to_input: "input_image".into(),
            }],
            root: UiNodeIndex(1),
        };
        // Node 2 is not upstream of the root, so it must not even be built -
        // but the two labels are what keeps the first two from colliding.
        compile(&ui_graph).unwrap();

        let both_upstream = UiGraph {
            connections: vec![
                UiConnection {
                    from: UiNodeIndex(0),
                    to: UiNodeIndex(1),
                    to_input: "input_image".into(),
                },
                UiConnection {
                    from: UiNodeIndex(2),
                    to: UiNodeIndex(1),
                    to_input: "input_image".into(),
                },
            ],
            ..ui_graph
        };
        compile(&both_upstream).unwrap();
    }

    #[test]
    fn two_instances_sharing_a_label_are_rejected() {
        let ui_graph = UiGraph {
            nodes: vec![
                ui_node(GENERATOR_ID, "same"),
                ui_node(POST_ID, "post"),
                ui_node(GENERATOR_ID, "same"),
            ],
            connections: vec![
                UiConnection {
                    from: UiNodeIndex(0),
                    to: UiNodeIndex(1),
                    to_input: "input_image".into(),
                },
                UiConnection {
                    from: UiNodeIndex(2),
                    to: UiNodeIndex(1),
                    to_input: "input_image".into(),
                },
            ],
            root: UiNodeIndex(1),
        };
        assert!(compile(&ui_graph).is_err());
    }

    /// An image pin the user left alone is filled in, so a post-process on its
    /// own is a valid graph rather than a compile error.
    #[test]
    fn unwired_post_process_compiles() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(POST_ID, "post")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        compile(&ui_graph).unwrap();
    }

    /// Two placements of an ISF with a `PERSISTENT` buffer and `TIME` call
    /// one function, whose builtins it declares once, each call keeping its
    /// own state.
    #[test]
    fn two_placements_of_a_stateful_scene_call_one_function() {
        let scenes = scenes();
        let alone = UiGraph {
            nodes: vec![ui_node(TRAIL_ID, "trail")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        let twice = UiGraph {
            nodes: vec![ui_node(TRAIL_ID, "trail 1"), ui_node(TRAIL_ID, "trail 2")],
            connections: vec![UiConnection {
                from: UiNodeIndex(0),
                to: UiNodeIndex(1),
                to_input: "input_image".into(),
            }],
            root: UiNodeIndex(1),
        };
        let function_count = |ui_graph| {
            compile_against(ui_graph, &scenes)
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
            let mut scenes = CallableScenes::new();
            scenes.insert(CallableScene::from_source(TRAIL_ID, name, 0, isf));
            let ui_graph = UiGraph {
                nodes: vec![ui_node(TRAIL_ID, "trail")],
                connections: vec![],
                root: UiNodeIndex(0),
            };
            let module = compile_against(&ui_graph, &scenes).unwrap();
            module
                .functions()
                .flat_map(|(_, function)| function.states.keys().copied().collect::<Vec<_>>())
                .collect::<BTreeSet<_>>()
        };
        let before = state_ids("trail.fs");
        assert!(!before.is_empty());
        assert_eq!(state_ids("renamed.fs"), before);
    }

    /// The `CallableScenes` a project hands every build share each scene's
    /// compile: a recompile of the graph compiles none of its scenes again.
    #[test]
    fn a_scene_compiles_once_across_builds() {
        let scenes = scenes();
        let ui_graph = UiGraph {
            nodes: vec![ui_node(GENERATOR_ID, "generator")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        let module = || {
            let scene = scenes.get(GENERATOR_ID).unwrap();
            scene.callee().compiled().unwrap().module.clone()
        };
        compile_against(&ui_graph, &scenes).unwrap();
        let first = module();
        compile_against(&ui_graph, &scenes.clone()).unwrap();
        let second = module();
        assert!(Arc::ptr_eq(&first, &second));
    }

    /// A scene that does not compile is reported on the node placing it,
    /// though the scenes compile together.
    #[test]
    fn a_scene_that_does_not_compile_points_at_its_node() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(POST_ID, "post"), ui_node(BROKEN_ID, "broken")],
            connections: vec![UiConnection {
                from: UiNodeIndex(1),
                to: UiNodeIndex(0),
                to_input: "input_image".into(),
            }],
            root: UiNodeIndex(0),
        };
        let error = compile_against(&ui_graph, &scenes()).unwrap_err();
        assert_eq!(
            error.find::<AuthoredId>(),
            Some(&ui_graph.nodes[1].authored_id)
        );
    }

    /// A scene that compiles degraded warns on the node placing it.
    #[test]
    fn a_scene_s_warning_points_at_its_node() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(READS_EARLY_ID, "reads early")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        let (_, warnings) = compile_with_warnings(&ui_graph, &scenes()).unwrap();
        let [warning] = warnings.as_slice() else {
            panic!("expected one warning, got {warnings:?}");
        };
        assert_eq!(
            warning.find::<AuthoredId>(),
            Some(&ui_graph.nodes[0].authored_id)
        );
    }

    #[test]
    fn unknown_scene_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(MISSING_ID, "missing")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        assert!(compile(&ui_graph).is_err());
    }

    #[test]
    fn unknown_input_name_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(GENERATOR_ID, "gen"), ui_node(POST_ID, "post")],
            connections: vec![UiConnection {
                from: UiNodeIndex(0),
                to: UiNodeIndex(1),
                to_input: "nope".into(),
            }],
            root: UiNodeIndex(1),
        };
        assert!(compile(&ui_graph).is_err());
    }

    #[test]
    fn a_cycle_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(POST_ID, "a"), ui_node(POST_ID, "b")],
            connections: vec![
                UiConnection {
                    from: UiNodeIndex(0),
                    to: UiNodeIndex(1),
                    to_input: "input_image".into(),
                },
                UiConnection {
                    from: UiNodeIndex(1),
                    to: UiNodeIndex(0),
                    to_input: "input_image".into(),
                },
            ],
            root: UiNodeIndex(1),
        };
        assert!(compile(&ui_graph).is_err());
    }

    #[test]
    fn a_dangling_root_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        assert!(compile(&ui_graph).is_err());
    }
}
