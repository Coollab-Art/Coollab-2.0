//! The graph the user authored in the UI, in a form no UI framework appears in,
//! and its translation into a `DataGraph` for `compiler` to compile.
//!
//! The editor flattens its own node-graph widget into a [`UiGraph`]; everything
//! from there on - resolving definitions, wiring pins, deciding what feeds the
//! pins the user left alone - happens here, so it is testable without a UI.

use crate::NodeConfig;
use compiler::data_graph::{DataGraph, DataNode, ErasedDataNode};
use compiler::ir::{DtnConstant, DtnFlatColorImage, DtnRenderSize, DtnSwitcher};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_variables};
use runtime::operations::prelude::{DtyFloat, DtyImage};
use scene_format::{ResolvedScenes, SceneId};
use std::collections::HashMap;
use utils::{OptionExt, Result, ResultExt, unsupported_error, user_error};
use values::prelude::ColorValue;

/// Addresses a node within one [`UiGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodeIndex(pub usize);

/// One node the user placed on the canvas.
#[derive(Debug, Clone)]
pub struct UiNode {
    /// Distinguishes two instances of the same definition. It becomes the
    /// node's variable-ID scope, so two nodes sharing one produce colliding
    /// variable IDs - see [[Node Identity]].
    pub instance_label: String,
    /// What the user authored on this instance beyond its wires.
    pub config: NodeConfig<SceneId>,
}

/// A wire, from a node's output to a named input pin of another.
#[derive(Debug, Clone)]
pub struct UiConnection {
    pub from: UiNodeIndex,
    pub to: UiNodeIndex,
    /// The input's *name*, never its position. An index breaks as soon as the
    /// node definition gains a pin, silently re-pointing every wire after the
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
/// Input pins the user left unwired are filled in here: image pins with black,
/// value pins with a blackboard variable the user can then drive.
pub fn build_data_graph(ui_graph: &UiGraph, scenes: &ResolvedScenes) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let mut producers: HashMap<UiNodeIndex, OutputPin<TypedAtConstruction>> = HashMap::new();

    // Dependency-first, so a node's producers already have an address by the
    // time it is added: a `DataGraph` child may only reference earlier children.
    for index in upstream_of_root(ui_graph)? {
        add_node(ui_graph, scenes, &mut graph, &mut producers, index).map_err(|error| {
            let label = node_at(ui_graph, index).map_or("?", |node| node.instance_label.as_str());
            error
                .context(format!("building the node '{label}'"))
                .attach(AtNode(index))
        })?;
    }

    let root = producers
        .get(&ui_graph.root)
        .internal_context("the graph has no output node")?;
    graph.set_output(*root);
    Ok(graph)
}

/// Attached to an error raised while building one node, so a UI can point at
/// it. Found with `error.find::<AtNode>()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtNode(pub UiNodeIndex);

/// One node into the graph, its inputs wired or filled in.
fn add_node(
    ui_graph: &UiGraph,
    scenes: &ResolvedScenes,
    graph: &mut DataGraph,
    producers: &mut HashMap<UiNodeIndex, OutputPin<TypedAtConstruction>>,
    index: UiNodeIndex,
) -> Result<()> {
    let ui_node = node_at(ui_graph, index)?;
    let mut node = instantiate(scenes, &ui_node.config, &ui_node.instance_label)?;

    for connection in ui_graph.connections.iter().filter(|c| c.to == index) {
        // The caller names the node.
        let producer = producers
            .get(&connection.from)
            .internal_context("it is fed by a node that has not been built yet")?;
        node.input_pin(&connection.to_input)
            .with_context(|| format!("it has no input named '{}'", connection.to_input))
            .fix("its file no longer declares that input: move the wire to another input, or remove it")?
            .connect(*producer)
            .fix(format!(
                "remove the wire into '{}', or plug in an output of the type it expects",
                connection.to_input
            ))?;
    }

    plug_unwired_image_inputs_with(graph, &mut node, black_image)?;
    plug_unwired_value_inputs_with_variables(graph, &mut node)?;

    // A node the user can wire to the rest of the graph has one output; a
    // multi-output node needs the UI to say which, and nothing says it yet.
    let output_count = node.output_pin_specs().len();
    if output_count != 1 {
        return Err(unsupported_error!(
            "the node has {output_count} outputs, but only a node with exactly one output can be wired yet"
        ));
    }
    let outputs = graph.add_erased_node(node);
    producers.insert(index, outputs.output_pin()?);
    Ok(())
}

/// What an image pin the user left alone is fed.
fn black_image(graph: &mut DataGraph, pin_name: &str) -> OutputPin<DtyImage> {
    let mut black = DtnFlatColorImage::new();
    black.label = Some(format!("black image for {pin_name}"));
    black
        .color
        .connect(graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 1.))));
    black.size.connect(graph.add_node(DtnRenderSize));
    graph.add_node(black)
}

fn node_at(ui_graph: &UiGraph, index: UiNodeIndex) -> Result<&UiNode> {
    ui_graph
        .nodes
        .get(index.0)
        .with_internal_context(|| format!("no node at index {}", index.0))
}

/// Resolve the scene and turn it into the node the compiler runs. The project
/// already holds each scene in the form the compiler understands, so a node
/// with nothing authored on it is just a clone of its prototype; only a node
/// carrying structural state needs building.
///
/// **This is also where a UI gets a node's pins from.** They depend on what the
/// user authored - a switcher has a `transition_duration` pin only once it has
/// a transition - so there is nothing short of the instance that knows them,
/// and no second path that could disagree with what compiles. See
/// `181-Pins Belong to the Node.md`.
pub fn instantiate(
    scenes: &ResolvedScenes,
    config: &NodeConfig<SceneId>,
    instance_label: &str,
) -> Result<Box<dyn ErasedDataNode>> {
    match config {
        NodeConfig::Plain(scene) => Ok(scenes.definition(*scene)?.instantiate(instance_label)),
        NodeConfig::Switcher {
            scenes: cards,
            transition,
        } => build_switcher(scenes, instance_label, cards, *transition),
    }
}

/// A switcher's scenes and transition are *gated units*, not nodes of the graph
/// it sits in: each is wrapped in a `DataGraph` of its own, with its unwired
/// pins filled in there, so the whole unit compiles and runs independently.
fn build_switcher(
    scenes: &ResolvedScenes,
    instance_label: &str,
    cards: &[SceneId],
    transition: Option<SceneId>,
) -> Result<Box<dyn ErasedDataNode>> {
    let mut switcher = DtnSwitcher::new();
    switcher.label = Some(instance_label.to_owned());
    switcher.subgraphs = cards
        .iter()
        .enumerate()
        .map(|(index, card)| {
            let label = format!("{instance_label} scene {index}");
            Ok(Box::new(unit_around(scenes, *card, label, |_, _| Ok(()))?) as Box<_>)
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(transition) = transition {
        let label = format!("{instance_label} transition");
        // The names a transition's parameters arrive under. The same three the
        // ISF compiler recognises - see `NodeDefinition::is_transition`.
        let unit = unit_around(scenes, transition, label, |graph, node| {
            let start = graph.add_input::<DtyImage>("startImage");
            let end = graph.add_input::<DtyImage>("endImage");
            let progress = graph.add_input::<DtyFloat>("progress");
            node.input_pin("startImage")?.connect(start)?;
            node.input_pin("endImage")?.connect(end)?;
            node.input_pin("progress")?.connect(progress)?;
            Ok(())
        })?;
        switcher.set_transition(Some(Box::new(unit)));
    }
    Ok(Box::new(switcher))
}

/// One node, alone in a `DataGraph` that is its whole compilation unit.
/// `connect_parameters` wires the unit's own inputs into it before the
/// leftovers are plugged, so a parameter is never mistaken for something the
/// user left alone.
fn unit_around(
    scenes: &ResolvedScenes,
    id: SceneId,
    label: String,
    connect_parameters: impl FnOnce(&mut DataGraph, &mut Box<dyn ErasedDataNode>) -> Result<()>,
) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let mut node = scenes.definition(id)?.instantiate(label);
    connect_parameters(&mut graph, &mut node)?;
    plug_unwired_image_inputs_with(&mut graph, &mut node, black_image)?;
    plug_unwired_value_inputs_with_variables(&mut graph, &mut node)?;
    let outputs = graph.add_erased_node(node);
    graph.set_output(outputs.output_pin()?);
    Ok(graph)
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
    use scene_format::{ResolvedFile, ResolvedScene, SceneFormat};
    use std::path::Path;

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

    const TRANSITION: &str = r#"/*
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

    const GENERATOR_ID: SceneId = SceneId::from_raw(1);
    const POST_ID: SceneId = SceneId::from_raw(2);
    const TRANSITION_ID: SceneId = SceneId::from_raw(3);
    const MISSING_ID: SceneId = SceneId::from_raw(4);

    /// What a project resolves its scenes to, here three ISFs.
    fn scenes() -> ResolvedScenes {
        let mut scenes = ResolvedScenes::new();
        for (id, name, fragment) in [
            (GENERATOR_ID, "generator.fs", GENERATOR),
            (POST_ID, "post.fs", POST_PROCESS),
            (TRANSITION_ID, "crossfade.fs", TRANSITION),
        ] {
            let read = isf::Shader::read_beside(Path::new("nowhere"), name, fragment).unwrap();
            let definition = read
                .content
                .definition(name, &ResolvedFile::unhashed(&read.files))
                .map(|(definition, _)| definition);
            scenes.insert(
                id,
                ResolvedScene {
                    name: name.to_owned(),
                    definition,
                    key: 0,
                },
            );
        }
        scenes
    }

    fn ui_node(scene: SceneId, instance_label: &str) -> UiNode {
        UiNode {
            instance_label: instance_label.into(),
            config: NodeConfig::Plain(scene),
        }
    }

    /// The graph is only worth anything if it reaches an executable desc, so
    /// every case goes all the way through the compiler rather than inspecting
    /// the `DataGraph` (whose shape nobody depends on).
    fn compile(ui_graph: &UiGraph) -> Result<()> {
        let graph = build_data_graph(ui_graph, &scenes())?;
        compiler::compile(Box::new(graph))?;
        Ok(())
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

    /// Two instances of one ISF share a variable-ID scope unless their labels
    /// differ, and codegen rejects the collision. The editor gives each placed
    /// node its own label precisely to avoid this - see [[Node Identity]].
    #[test]
    fn two_instances_of_the_same_definition_compile() {
        let ui_graph = UiGraph {
            nodes: vec![
                ui_node(GENERATOR_ID, "generator 1"),
                ui_node(POST_ID, "post"),
                ui_node(GENERATOR_ID, "generator 2"),
            ],
            connections: vec![UiConnection {
                from: UiNodeIndex(0),
                to: UiNodeIndex(1),
                to_input: "inputImage".into(),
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
                    to_input: "inputImage".into(),
                },
                UiConnection {
                    from: UiNodeIndex(2),
                    to: UiNodeIndex(1),
                    to_input: "inputImage".into(),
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
                    to_input: "inputImage".into(),
                },
                UiConnection {
                    from: UiNodeIndex(2),
                    to: UiNodeIndex(1),
                    to_input: "inputImage".into(),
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

    #[test]
    fn unknown_definition_is_an_error() {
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
                    to_input: "inputImage".into(),
                },
                UiConnection {
                    from: UiNodeIndex(1),
                    to: UiNodeIndex(0),
                    to_input: "inputImage".into(),
                },
            ],
            root: UiNodeIndex(1),
        };
        assert!(compile(&ui_graph).is_err());
    }

    /// The end-to-end shape the editor produces: a switcher whose scenes and
    /// transition are library nodes, compiled into the tree of units the
    /// runtime executes.
    #[test]
    fn a_switcher_compiles_with_its_scenes_and_transition() {
        let ui_graph = UiGraph {
            nodes: vec![UiNode {
                instance_label: "switcher".into(),
                config: NodeConfig::Switcher {
                    scenes: vec![GENERATOR_ID, GENERATOR_ID],
                    transition: Some(TRANSITION_ID),
                },
            }],
            connections: vec![],
            root: UiNodeIndex(0),
        };

        let graph = build_data_graph(&ui_graph, &scenes()).unwrap();
        compiler::compile(Box::new(graph)).unwrap();
    }

    /// The two scenes above are the *same* definition, so they would share a
    /// variable-ID scope if the units were not labelled apart - the collision
    /// codegen rejects. See [[Node Identity]].
    #[test]
    fn two_scenes_of_the_same_definition_do_not_collide() {
        let ui_graph = UiGraph {
            nodes: vec![UiNode {
                instance_label: "switcher".into(),
                config: NodeConfig::Switcher {
                    scenes: vec![GENERATOR_ID, GENERATOR_ID],
                    transition: None,
                },
            }],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        compile(&ui_graph).unwrap();
    }

    /// A node that is not a transition would be handed parameters it does not
    /// declare, so building the unit fails rather than the frame doing.
    #[test]
    fn a_transition_that_is_not_one_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![UiNode {
                instance_label: "switcher".into(),
                config: NodeConfig::Switcher {
                    scenes: vec![GENERATOR_ID],
                    transition: Some(POST_ID),
                },
            }],
            connections: vec![],
            root: UiNodeIndex(0),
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
