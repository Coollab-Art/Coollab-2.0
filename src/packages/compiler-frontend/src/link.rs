//! DISABLED (not compiled - its `mod` declaration in `lib.rs` is commented out)
//! pending the full layer/linker redesign. It predates the IR design; its only
//! consumer (`editor-dioxus`) is excluded from the workspace. It targets
//! APIs from before the composite-node model (nesting blackbox `IrNode` layers), so re-enabling it means
//! updating it to the composite append model.
//!
//! Linker: composes blackbox `IrNode` leaves (ISF shaders, videos) into a scene
//! `IrGraph`, returned as a single `IrNode`. Each leaf is nested as a node; a
//! Modifier's primary image input (`inputImage`) is wired to the previous layer's
//! output, and any image input no composition drives is plugged with the magenta
//! debug fallback so the graph codegens. Layer roles (Generator / Modifier /
//! Transition) are derived from the leaves' image-input pin names, by convention
//! (replacing the retired `CompiledModule`/`ModuleSignature`). Background in
//! `85-IrGraph and OpList.md`, `105-Graph as Node and Ir Wrapper.md`, and
//! `106-Compile Functions Return IrNode.md`.

use crate::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_variables};
use compiler::ir::*;
use runtime::operations::prelude::*;
use utils::Result;
use values::prelude::ColorValue;

/// A layer's composition role, derived from its image-input pin names.
enum LayerRole {
    /// No primary image input.
    Generator,
    /// Consumes one primary image input (`inputImage`).
    Modifier,
    /// Consumes two primary image inputs (`startImage` + `endImage`).
    Transition,
}

/// Chain a sequence of layers into a single Generator scene. The first layer must
/// be a `Generator`; subsequent layers must be `Modifier`s whose `inputImage` gets
/// wired to the previous layer's output. `Transition` and mid-chain `Generator`
/// are configuration mistakes and produce `Err`. Image inputs no layer drives are
/// plugged with the magenta debug fallback (until editor-UI-driven wiring exists);
/// value inputs no layer drives are plugged with blackboard variables registered
/// into `ctx`, handing them to the user.
pub fn link_chain(
    layers: impl IntoIterator<Item = IrNode>,
    ctx: &mut IrConstructionCtx,
) -> Result<IrNode> {
    let mut layers = layers.into_iter();
    let first = layers
        .next()
        .ok_or("link_chain: cannot chain an empty layer list")?;

    match classify(&first)? {
        LayerRole::Generator => {}
        LayerRole::Modifier => {
            return Err(format!(
                "link_chain: first layer '{}' is a Modifier; a chain must start with a Generator (use `link_modifier_chain_onto` if you have an upstream source)",
                label(&first),
            )
            .into());
        }
        LayerRole::Transition => {
            return Err(format!(
                "link_chain: first layer '{}' is a Transition; transitions cannot be chained (a chain produces a single image; use `link_transition_onto` when it exists)",
                label(&first),
            )
            .into());
        }
    }

    let mut parent = IrGraph::new();
    let chain_label = first.label().map(str::to_owned);
    let mut previous_output = nest_layer(&mut parent, first, None, ctx)?;

    for layer in layers {
        previous_output = append_modifier(&mut parent, previous_output, layer, ctx)?;
    }

    parent.set_output(previous_output);
    parent.label = chain_label;
    Ok(parent.into_node())
}

/// Append a chain of Modifier layers onto an existing parent-graph node (an
/// upstream image source already in `parent`, e.g. a Switcher node). Returns the
/// output of the last appended layer. Every layer must be a `Modifier`;
/// `Generator` and `Transition` are errors.
pub fn link_modifier_chain_onto(
    parent: &mut IrGraph,
    upstream: impl IntoOutputPin,
    modifiers: impl IntoIterator<Item = IrNode>,
    ctx: &mut IrConstructionCtx,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut previous_output = upstream.into_output_pin();
    for layer in modifiers {
        previous_output = append_modifier(parent, previous_output, layer, ctx)?;
    }
    Ok(previous_output)
}

fn append_modifier(
    parent: &mut IrGraph,
    previous_output: OutputPin<TypedAtConstruction>,
    layer: IrNode,
    ctx: &mut IrConstructionCtx,
) -> Result<OutputPin<TypedAtConstruction>> {
    match classify(&layer)? {
        LayerRole::Modifier => nest_layer(parent, layer, Some(previous_output), ctx),
        LayerRole::Generator => Err(format!(
            "link: layer '{}' is a Generator in the middle of a chain; chaining would discard the previous output, which is almost certainly a configuration mistake",
            label(&layer),
        )
        .into()),
        LayerRole::Transition => Err(format!(
            "link: layer '{}' is a Transition; a chain provides only one upstream (transitions need two images plus progress, use `link_transition_onto` when it exists)",
            label(&layer),
        )
        .into()),
    }
}

/// Nest `layer` as a node in `parent`: wire its `inputImage` to `primary` (for a
/// Modifier), plug any remaining unwired image input with magenta and any unwired
/// value input with a blackboard variable, and add it. Returns its output.
fn nest_layer(
    parent: &mut IrGraph,
    mut layer: IrNode,
    primary: Option<OutputPin<TypedAtConstruction>>,
    ctx: &mut IrConstructionCtx,
) -> Result<OutputPin<TypedAtConstruction>> {
    if let Some(primary) = primary {
        layer.input_pin("inputImage")?.connect(primary)?;
    }
    plug_unwired_image_inputs_with(parent, &mut layer, add_magenta_fallback)?;
    plug_unwired_value_inputs_with_variables(parent, &mut layer, ctx)?;
    parent.add_node(layer).output_pin()
}

/// Classify a layer by its image-input pin names (ISF conventions): `inputImage`
/// -> Modifier, `startImage` + `endImage` -> Transition, none -> Generator.
///
/// SUPERSEDED: `compiler::effect_role` is now the one place this convention is
/// spelled, and it reads a `DataNode` rather than an `IrNode`. Call that when
/// reviving this module instead of keeping this copy - `161-ISF Transition
/// Tests.md` rejected having the pin names in two places.
fn classify(layer: &IrNode) -> Result<LayerRole> {
    let has_input = has_image_input(layer, "inputImage");
    let has_start = has_image_input(layer, "startImage");
    let has_end = has_image_input(layer, "endImage");
    match (has_input, has_start, has_end) {
        (false, false, false) => Ok(LayerRole::Generator),
        (true, false, false) => Ok(LayerRole::Modifier),
        (false, true, true) => Ok(LayerRole::Transition),
        (false, true, false) => Err(format!(
            "layer '{}' declares `startImage` without a matching `endImage` (the Transition convention requires both)",
            label(layer),
        )
        .into()),
        (false, false, true) => Err(format!(
            "layer '{}' declares `endImage` without a matching `startImage` (the Transition convention requires both)",
            label(layer),
        )
        .into()),
        _ => Err(format!(
            "layer '{}' declares both `inputImage` and `startImage`/`endImage`; these conventions are mutually exclusive (Modifier vs Transition)",
            label(layer),
        )
        .into()),
    }
}

fn has_image_input(layer: &IrNode, name: &str) -> bool {
    layer
        .input_pins()
        .iter()
        .any(|pin| pin.name() == name && pin.data_type() == DataType::Image)
}

fn label(layer: &IrNode) -> &str {
    layer.label().unwrap_or("<unnamed>")
}

/// The magenta debug fallback image: a `FlatColorImage` op the linker wires into a pin
/// that has no real producer. Returns its output.
fn add_magenta_fallback(parent: &mut IrGraph, _pin_name: &str) -> OutputPin<DtyImage> {
    let color = parent.add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.)));
    let mut flat_color = DtnFlatColorImage::new();
    flat_color.color.connect(color);
    flat_color.size.connect(parent.add_node(DtnRenderSize));
    parent.add_node(flat_color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::PathValue;

    /// A generator leaf (a LoadImage graph, no image inputs), returned as a node.
    fn generator(label: &str) -> IrNode {
        let mut graph = IrGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new("dummy.png")));
        let mut load_image = DtnLoadImage::new();
        load_image.label = Some(label.to_owned());
        load_image.path.connect(path);
        let idx = graph.add_node(load_image);
        graph.set_output(idx);
        graph.label = Some(label.to_owned());
        graph.into_node()
    }

    /// A modifier leaf: a generator plus an `inputImage` input pin.
    fn modifier(label: &str) -> IrNode {
        let mut graph = generator_graph(label);
        graph.add_input::<DtyImage>("inputImage");
        graph.into_node()
    }

    /// A transition leaf: a generator plus `startImage` + `endImage` input pins.
    fn transition(label: &str) -> IrNode {
        let mut graph = generator_graph(label);
        graph.add_input::<DtyImage>("startImage");
        graph.add_input::<DtyImage>("endImage");
        graph.into_node()
    }

    /// The generator body shared by the leaf builders (a LoadImage with an output).
    fn generator_graph(label: &str) -> IrGraph {
        let mut graph = IrGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new("dummy.png")));
        let mut load_image = DtnLoadImage::new();
        load_image.path.connect(path);
        let idx = graph.add_node(load_image);
        graph.set_output(idx);
        graph.label = Some(label.to_owned());
        graph
    }

    fn expect_graph(node: IrNode) -> Box<IrGraph> {
        match node {
            IrNode::Graph(graph) => graph,
            other => panic!("expected a Graph node, got {other:?}"),
        }
    }

    fn expect_err<T>(result: Result<T>) -> String {
        match result {
            Ok(_) => panic!("expected Err"),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn link_chain_rejects_empty_input() {
        assert!(link_chain(std::iter::empty(), &mut IrConstructionCtx::default()).is_err());
    }

    #[test]
    fn link_chain_rejects_leading_modifier() {
        let err = expect_err(link_chain(
            vec![modifier("mod")],
            &mut IrConstructionCtx::default(),
        ));
        assert!(err.contains("Modifier"));
    }

    #[test]
    fn link_chain_rejects_leading_transition() {
        let err = expect_err(link_chain(
            vec![transition("trans")],
            &mut IrConstructionCtx::default(),
        ));
        assert!(err.contains("Transition"));
    }

    #[test]
    fn link_chain_rejects_generator_after_first() {
        let err = expect_err(link_chain(
            vec![generator("a"), generator("b")],
            &mut IrConstructionCtx::default(),
        ));
        assert!(err.contains("Generator"));
    }

    #[test]
    fn link_chain_rejects_transition_in_middle() {
        let err = expect_err(link_chain(
            vec![generator("a"), transition("t")],
            &mut IrConstructionCtx::default(),
        ));
        assert!(err.contains("Transition"));
    }

    #[test]
    fn link_chain_single_generator_returns_a_graph_with_output() {
        let graph = expect_graph(
            link_chain(vec![generator("solo")], &mut IrConstructionCtx::default()).unwrap(),
        );
        assert!(graph.output().is_some());
    }

    #[test]
    fn link_chain_generator_plus_modifier_links() {
        let graph = expect_graph(
            link_chain(
                vec![generator("gen"), modifier("mod")],
                &mut IrConstructionCtx::default(),
            )
            .unwrap(),
        );
        // Two layer nodes, no magenta (the modifier's only image pin is wired).
        assert_eq!(graph.nodes.len(), 2);
        assert_eq!(
            graph.output(),
            Some(OutputPinAddress {
                node: NodeIndex(1),
                output: 0,
            })
        );
        // The generator's output feeds the modifier's `inputImage` pin.
        assert_eq!(
            graph.nodes[1].input_pins()[0].from(),
            Some(OutputPinAddress {
                node: NodeIndex(0),
                output: 0,
            })
        );
    }

    #[test]
    fn link_modifier_chain_onto_rejects_generator() {
        let mut parent = IrGraph::new();
        let path = parent.add_node(DtnConstant::new(PathValue::new("dummy.png")));
        let mut load_image = DtnLoadImage::new();
        load_image.path.connect(path);
        let upstream = parent.add_node(load_image);
        let result = link_modifier_chain_onto(
            &mut parent,
            upstream,
            vec![generator("oops")],
            &mut IrConstructionCtx::default(),
        );
        assert!(result.is_err());
    }

    /// A modifier with an auxiliary image input (not driven by the chain) gets it
    /// plugged with the magenta fallback, and the result codegens.
    #[test]
    fn auxiliary_image_pins_get_magenta_and_codegen() {
        let mut graph = generator_graph("gen");
        graph.add_input::<DtyImage>("inputImage");
        graph.add_input::<DtyImage>("aux");
        let modifier_with_aux = graph.into_node();

        let scene = expect_graph(
            link_chain(
                vec![generator("base"), modifier_with_aux],
                &mut IrConstructionCtx::default(),
            )
            .unwrap(),
        );

        // The modifier node (whichever index; magenta nodes precede it) has its
        // `aux` pin fed by a FlatColorImage (the magenta fallback).
        let aux_from = scene
            .nodes
            .iter()
            .flat_map(|node| node.input_pins())
            .find(|pin| pin.name() == "aux")
            .and_then(|pin| pin.from())
            .expect("aux pin should be plugged with magenta");
        assert!(matches!(
            scene.nodes[aux_from.node.0],
            IrNode::FlatColorImage(_)
        ));

        // The whole scene codegens (every pin is plugged).
        assert!(codegen(&scene).is_ok());
    }
}
