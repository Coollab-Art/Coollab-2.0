//! The graph the user authored in the UI, in a form no UI framework appears in,
//! and its translation into a `DataGraph` for `compiler` to compile.
//!
//! The editor flattens its own node-graph widget into a [`UiGraph`]; everything
//! from there on - resolving definitions, wiring pins, deciding what feeds the
//! pins the user left alone - happens here, so it is testable without a UI.

use crate::nodeslib::{NodeDefinitionId, NodesLibrary};
use compiler::data_graph::{DataGraph, DataNode};
use compiler::ir::{DtnConstant, DtnFlatColorImage, DtnRenderSize};
use compiler::isf::DtnIsf;
use compiler::pin::OutputPin;
use compiler::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_variables};
use runtime::operations::prelude::DtyImage;
use std::collections::HashMap;
use std::path::Path;
use utils::Result;
use values::prelude::ColorValue;

/// Addresses a node within one [`UiGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodeIndex(pub usize);

/// One node the user placed on the canvas.
#[derive(Debug, Clone)]
pub struct UiNode {
    pub definition: NodeDefinitionId,
    /// Distinguishes two instances of the same definition. It becomes the
    /// node's variable-ID scope, so two nodes sharing one produce colliding
    /// variable IDs - see [[Node Identity]].
    pub instance_label: String,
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
pub fn build_data_graph(
    ui_graph: &UiGraph,
    library: &NodesLibrary,
    nodes_root: &Path,
) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let mut producers: HashMap<UiNodeIndex, OutputPin<DtyImage>> = HashMap::new();

    // Dependency-first, so a node's producers already have an address by the
    // time it is added: a `DataGraph` child may only reference earlier children.
    for index in upstream_of_root(ui_graph)? {
        let ui_node = node_at(ui_graph, index)?;
        let mut node = instantiate(ui_node, library, nodes_root)?;

        for connection in ui_graph.connections.iter().filter(|c| c.to == index) {
            let producer = producers.get(&connection.from).ok_or_else(|| {
                format!(
                    "node '{}' is fed by a node that has not been built yet",
                    ui_node.instance_label
                )
            })?;
            node.input_pin(&connection.to_input)
                .map_err(|error| {
                    format!(
                        "node '{}' has no input named '{}': {error}",
                        ui_node.instance_label, connection.to_input
                    )
                })?
                .connect(*producer)?;
        }

        plug_unwired_image_inputs_with(&mut graph, &mut node, |graph, pin_name| {
            let mut black = DtnFlatColorImage::new();
            black.label = Some(format!("black image for {pin_name}"));
            black
                .color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 1.))));
            black.size.connect(graph.add_node(DtnRenderSize));
            graph.add_node(black)
        })?;
        plug_unwired_value_inputs_with_variables(&mut graph, &mut node)?;

        producers.insert(index, graph.add_node(node));
    }

    let root = producers
        .get(&ui_graph.root)
        .ok_or("the graph has no output node")?;
    graph.set_output(*root);
    Ok(graph)
}

fn node_at(ui_graph: &UiGraph, index: UiNodeIndex) -> Result<&UiNode> {
    ui_graph
        .nodes
        .get(index.0)
        .ok_or_else(|| format!("no node at index {}", index.0).into())
}

/// Resolve the definition and turn it into the node the compiler understands.
/// Every library node is an ISF today, so there is one constructor; a registry
/// appears here when builtin nodes join the library.
fn instantiate(ui_node: &UiNode, library: &NodesLibrary, nodes_root: &Path) -> Result<DtnIsf> {
    let definition = &ui_node.definition;
    let node = library.find(definition).ok_or_else(|| {
        format!(
            "no node named '{}' in category '{}' of tab '{}'. It may have been renamed or deleted on disk.",
            definition.name, definition.category, definition.tab
        )
    })?;
    let folder = nodes_root.join(&definition.tab).join(&definition.category);
    let mut isf = DtnIsf::new(&folder, &node.content, &definition.name)?;
    isf.label = ui_node.instance_label.clone();
    Ok(isf)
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
                return Err(format!(
                    "the nodes form a cycle, passing through '{name}'. Remove one of the wires in the loop."
                )
                .into());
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

    fn def_id(name: &str) -> NodeDefinitionId {
        NodeDefinitionId {
            tab: "2D".into(),
            category: "Test".into(),
            name: name.into(),
        }
    }

    fn library() -> NodesLibrary {
        let mut library = NodesLibrary::default();
        library
            .add_or_replace_node(&def_id("generator.fs"), GENERATOR.into())
            .unwrap();
        library
            .add_or_replace_node(&def_id("post.fs"), POST_PROCESS.into())
            .unwrap();
        library
    }

    fn ui_node(name: &str, instance_label: &str) -> UiNode {
        UiNode {
            definition: def_id(name),
            instance_label: instance_label.into(),
        }
    }

    /// The graph is only worth anything if it reaches an executable desc, so
    /// every case goes all the way through the compiler rather than inspecting
    /// the `DataGraph` (whose shape nobody depends on).
    fn compile(ui_graph: &UiGraph) -> Result<()> {
        let graph = build_data_graph(ui_graph, &library(), Path::new("nodes"))?;
        compiler::compile(Box::new(graph))?;
        Ok(())
    }

    #[test]
    fn single_generator_compiles() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node("generator.fs", "generator")],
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
                ui_node("generator.fs", "generator 1"),
                ui_node("post.fs", "post"),
                ui_node("generator.fs", "generator 2"),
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
                ui_node("generator.fs", "same"),
                ui_node("post.fs", "post"),
                ui_node("generator.fs", "same"),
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
            nodes: vec![ui_node("post.fs", "post")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        compile(&ui_graph).unwrap();
    }

    #[test]
    fn unknown_definition_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node("missing.fs", "missing")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        assert!(compile(&ui_graph).is_err());
    }

    #[test]
    fn unknown_input_name_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node("generator.fs", "gen"), ui_node("post.fs", "post")],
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
            nodes: vec![ui_node("post.fs", "a"), ui_node("post.fs", "b")],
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
