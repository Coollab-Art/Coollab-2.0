//! Linker: combines `CompiledModule`s into a single parent `IrGraph`. Each
//! input module is instantiated as one `OperationKind::Subgraph` node, with its
//! image pins wired by setting each consumed pin's `from`. Auxiliary image pins
//! (the ones the linker doesn't drive) are plugged with the magenta debug
//! fallback at wrap time; any other unwired pin is a lowering error. Background
//! in `71-Compiled Module and Linker.md` and `85-IrGraph and OpList.md`.

use crate::compiled_module::{CompiledModule, ModuleSignature};
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use utils::Result;
use values::prelude::ColorValue;

/// Chain a sequence of modules into a single Generator module. The first
/// module must be a `Generator`; subsequent modules must be `Modifier`s
/// whose `input_image_pin` gets wired to the previous subgraph's output.
/// `Transition` and `Generator` mid-chain are configuration mistakes and
/// produce `Err`.
///
/// Auxiliary image pins on inner modules are plugged with the magenta debug
/// fallback when the module is wrapped (until editor-UI-driven wiring exists).
pub fn link_chain(modules: impl IntoIterator<Item = CompiledModule>) -> Result<CompiledModule> {
    let mut modules = modules.into_iter();
    let first = modules
        .next()
        .ok_or("link_chain: cannot chain an empty module list")?;

    match &first.signature {
        ModuleSignature::Generator => {}
        ModuleSignature::Modifier { .. } => {
            return Err(format!(
                "link_chain: first module '{label}' is a Modifier; a chain must start with a Generator (use `link_modifier_chain_onto` if you have an upstream source)",
                label = first.label,
            )
            .into());
        }
        ModuleSignature::Transition { .. } => {
            return Err(format!(
                "link_chain: first module '{label}' is a Transition; transitions cannot be chained (a chain produces a single image; use `link_transition_onto` when it exists)",
                label = first.label,
            )
            .into());
        }
    }

    let mut parent = IrGraph::default();
    let chain_label = first.label.clone();
    let mut previous_output = wrap_module_as_subgraph(&mut parent, first);

    for module in modules {
        previous_output = match module.signature {
            ModuleSignature::Modifier { input_image_pin } => append_modifier(
                &mut parent,
                previous_output,
                module,
                input_image_pin,
                "link_chain",
            )?,
            ModuleSignature::Generator => {
                return Err(format!(
                    "link_chain: module '{label}' is a Generator in the middle of a chain; chaining would discard the previous output, which is almost certainly a configuration mistake",
                    label = module.label,
                )
                .into());
            }
            ModuleSignature::Transition { .. } => {
                return Err(format!(
                    "link_chain: module '{label}' is a Transition; a chain provides only one upstream (transitions need two images plus progress, use `link_transition_onto` when it exists)",
                    label = module.label,
                )
                .into());
            }
        };
    }

    parent.set_output(previous_output);

    Ok(CompiledModule {
        graph: parent,
        signature: ModuleSignature::Generator,
        auxiliary_image_pin_indices: Vec::new(),
        label: chain_label,
    })
}

/// Append a chain of Modifier modules onto an existing parent-graph node.
/// Like `link_chain`, but the upstream image source is an existing node in
/// the parent graph (e.g. a Switcher node, a Video node). Returns the index
/// of the last appended subgraph node so the caller can set it as the
/// parent's output if desired.
///
/// Every module in `modifiers` must be a `Modifier`; `Generator` and
/// `Transition` are errors. Each module's Blackboard variables are drained
/// into `parent.variables`.
pub fn link_modifier_chain_onto(
    parent: &mut IrGraph,
    upstream: IrPinRef,
    modifiers: impl IntoIterator<Item = CompiledModule>,
) -> Result<IrPinRef> {
    let mut previous_output = upstream;
    for module in modifiers {
        previous_output = match module.signature {
            ModuleSignature::Modifier { input_image_pin } => append_modifier(
                parent,
                previous_output,
                module,
                input_image_pin,
                "link_modifier_chain_onto",
            )?,
            ModuleSignature::Generator => {
                return Err(format!(
                    "link_modifier_chain_onto: module '{label}' is a Generator; only Modifiers can be chained onto an existing upstream",
                    label = module.label,
                )
                .into());
            }
            ModuleSignature::Transition { .. } => {
                return Err(format!(
                    "link_modifier_chain_onto: module '{label}' is a Transition; transitions need two upstreams, not one",
                    label = module.label,
                )
                .into());
            }
        };
    }
    Ok(previous_output)
}

/// `context_label` is prepended to wiring errors so the caller's identity
/// shows up in the message.
fn append_modifier(
    parent: &mut IrGraph,
    previous_output: IrPinRef,
    module: CompiledModule,
    input_image_pin: usize,
    context_label: &str,
) -> Result<IrPinRef> {
    let module_label = module.label.clone();
    let subgraph_node = wrap_module_as_subgraph(parent, module);
    wire_input_pin(parent, subgraph_node, input_image_pin, previous_output)
        .map_err(|error| format!("{context_label}: while wiring '{module_label}': {error}"))?;
    Ok(subgraph_node)
}

/// Connect `source`'s output to an input pin of an existing `Subgraph` node.
/// Errors if the named node isn't a Subgraph or if `pin_index` is out of range.
/// The linker functions use this; UIs that wire auxiliary pins will also use it.
pub fn wire_input_pin(
    parent: &mut IrGraph,
    subgraph_node: IrPinRef,
    pin_index: usize,
    source: IrPinRef,
) -> Result<()> {
    let node_index = subgraph_node.node;
    let node = parent
        .nodes
        .get(node_index.0)
        .ok_or_else(|| format!("wire_input_pin: subgraph node {node_index:?} out of bounds"))?;
    if !matches!(node, IrNode::Subgraph(_)) {
        return Err(format!("wire_input_pin: node {node_index:?} is not a Subgraph node").into());
    }
    let pin_count = node.input_pins().len();
    if pin_index >= pin_count {
        return Err(format!(
            "wire_input_pin: pin {pin_index} out of bounds on subgraph {node_index:?} (has {pin_count} pins)",
        )
        .into());
    }
    parent.wire(subgraph_node, pin_index, source);
    Ok(())
}

/// Drains the module's Blackboard variables into `parent.variables` and adds a
/// `Subgraph` operation with one image input pin per `signature_input_pins`.
/// Auxiliary pins (`auxiliary_image_pin_indices`) are plugged with the magenta
/// debug fallback; linker callers then `wire_input_pin` the primary/start/end
/// pins they know about. Public so a standalone driver (test harness, single-ISF
/// preview) can wrap one module and plug its pins directly.
pub fn wrap_module_as_subgraph(parent: &mut IrGraph, module: CompiledModule) -> IrPinRef {
    let label = Some(module.label);
    let auxiliary_image_pin_indices = module.auxiliary_image_pin_indices;
    let mut graph = module.graph;

    debug_assert!(
        graph.output.is_some(),
        "wrap_module_as_subgraph: module's graph has no output set"
    );

    // Blackboard variables live at the top-level Blackboard, not inside the
    // subgraph's own graph (the runtime reads them via shared.variables, not
    // from the subgraph's variables list). Drain to avoid double-registration.
    parent.variables.append(&mut graph.variables);

    let image_inputs = graph
        .signature_input_pins
        .iter()
        .map(|_| IrInputPin::new("input"))
        .collect();

    let subgraph_node = parent.add_node(IrnSubgraph {
        label,
        inner: Box::new(graph),
        image_inputs,
    });

    // Auxiliary pins have no linker-supplied producer: plug them with magenta so
    // the graph lowers (every pin must be plugged). One shared node feeds them all.
    if !auxiliary_image_pin_indices.is_empty() {
        let magenta = add_magenta_fallback(parent);
        for pin_index in auxiliary_image_pin_indices {
            parent.wire(subgraph_node, pin_index, magenta);
        }
    }

    subgraph_node.into()
}

/// The magenta debug fallback image: a `FlatColor` op the builder wires into a
/// pin that has no real producer. Returns its output.
fn add_magenta_fallback(parent: &mut IrGraph) -> IrPinRef {
    let color = parent.add_node(IrnConstant::new(ColorValue {
        r: 1.,
        g: 0.,
        b: 1.,
        a: 1.,
    }));
    let mut flat_color = IrnFlatColor::new();
    flat_color.color.connect_raw(color);
    flat_color.size.connect(parent.add_node(IrnRenderSize));
    parent.add_node(flat_color).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler_backend::ir::InputPinDesc;
    use values::prelude::PathValue;

    fn empty_generator(label: &str) -> CompiledModule {
        let mut graph = IrGraph::default();
        // The linker requires an output to be set; add a dummy node.
        let path = graph.add_node(IrnConstant::new(PathValue::new("dummy.png")));
        let mut load_image = IrnLoadImage::new(false);
        load_image.label = Some(label.to_owned());
        load_image.path.connect_raw(path);
        let idx = graph.add_node(load_image);
        graph.set_output(idx);
        CompiledModule {
            graph,
            signature: ModuleSignature::Generator,
            auxiliary_image_pin_indices: Vec::new(),
            label: label.to_owned(),
        }
    }

    fn modifier(label: &str, pin: usize) -> CompiledModule {
        let mut module = empty_generator(label);
        module.signature = ModuleSignature::Modifier {
            input_image_pin: pin,
        };
        // Declare the input pin so wrap_module_as_subgraph allocates a slot for it.
        module.graph.signature_input_pins.push(InputPinDesc {
            label: "primary".to_owned(),
        });
        module
    }

    fn transition(label: &str) -> CompiledModule {
        let mut module = empty_generator(label);
        module.signature = ModuleSignature::Transition {
            from_image_pin: 0,
            to_image_pin: 1,
        };
        module
    }

    #[test]
    fn link_chain_rejects_empty_input() {
        let result = link_chain(std::iter::empty());
        assert!(result.is_err());
    }

    fn expect_err(result: Result<CompiledModule>) -> String {
        match result {
            Ok(_) => panic!("expected Err"),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn link_chain_rejects_leading_modifier() {
        let err = expect_err(link_chain(vec![modifier("mod", 0)]));
        assert!(err.contains("Modifier"));
    }

    #[test]
    fn link_chain_rejects_leading_transition() {
        let err = expect_err(link_chain(vec![transition("trans")]));
        assert!(err.contains("Transition"));
    }

    #[test]
    fn link_chain_rejects_generator_after_first() {
        let err = expect_err(link_chain(vec![empty_generator("a"), empty_generator("b")]));
        assert!(err.contains("Generator"));
    }

    #[test]
    fn link_chain_rejects_transition_in_middle() {
        let err = expect_err(link_chain(vec![empty_generator("a"), transition("t")]));
        assert!(err.contains("Transition"));
    }

    #[test]
    fn link_chain_single_generator_returns_generator_module() {
        let module = link_chain(vec![empty_generator("solo")]).unwrap();
        assert!(matches!(module.signature, ModuleSignature::Generator));
        assert!(module.graph.output.is_some());
    }

    #[test]
    fn link_chain_generator_plus_modifier_links() {
        let module = link_chain(vec![empty_generator("gen"), modifier("mod", 0)]).unwrap();
        assert!(matches!(module.signature, ModuleSignature::Generator));
        // Two subgraph nodes were created in the parent graph.
        assert_eq!(module.graph.nodes.len(), 2);
        // The output is the last appended subgraph (node 1).
        assert_eq!(
            module.graph.output,
            Some(IrPinRef {
                node: NodeIndex(1),
                output: 0
            })
        );
        // The generator's output feeds the modifier's primary pin.
        assert_eq!(
            module.graph.nodes[1].input_pins()[0].from(),
            Some(IrPinRef {
                node: NodeIndex(0),
                output: 0
            })
        );
    }

    #[test]
    fn link_modifier_chain_onto_rejects_generator() {
        let mut parent = IrGraph::default();
        let path = parent.add_node(IrnConstant::new(PathValue::new("dummy.png")));
        let mut load_image = IrnLoadImage::new(false);
        load_image.path.connect_raw(path);
        let upstream = parent.add_node(load_image);
        let result =
            link_modifier_chain_onto(&mut parent, upstream.into(), vec![empty_generator("oops")]);
        assert!(result.is_err());
    }

    #[test]
    fn wire_input_pin_errors_on_out_of_bounds_node() {
        let mut parent = IrGraph::default();
        let bogus_node = IrPinRef {
            node: NodeIndex(999),
            output: 0,
        };
        let source = IrPinRef::new(NodeIndex(0));
        let result = wire_input_pin(&mut parent, bogus_node, 0, source);
        assert!(result.is_err());
    }

    #[test]
    fn wire_input_pin_errors_when_node_is_not_subgraph() {
        let mut parent = IrGraph::default();
        let path = parent.add_node(IrnConstant::new(PathValue::new("dummy.png")));
        let mut load_image = IrnLoadImage::new(false);
        load_image.path.connect_raw(path);
        let idx = parent.add_node(load_image);
        let source = IrPinRef::new(NodeIndex(0));
        let result = wire_input_pin(&mut parent, idx.into(), 0, source);
        assert!(result.is_err());
    }

    /// A generator declaring a primary pin (driven by the linker) plus an
    /// auxiliary pin (index 1) the linker leaves alone.
    fn generator_with_auxiliary_pin(label: &str) -> CompiledModule {
        let mut module = empty_generator(label);
        module.graph.signature_input_pins.push(InputPinDesc {
            label: "primary".to_owned(),
        });
        module.graph.signature_input_pins.push(InputPinDesc {
            label: "aux".to_owned(),
        });
        module.auxiliary_image_pin_indices = vec![1];
        module
    }

    #[test]
    fn wrap_plugs_auxiliary_pins_with_magenta_and_lowers() {
        let mut parent = IrGraph::default();
        let subgraph = wrap_module_as_subgraph(&mut parent, generator_with_auxiliary_pin("gen"));
        let subgraph_index = subgraph.node;

        // The auxiliary pin (index 1) is fed by a FlatColor (the magenta fallback).
        let aux_from = parent.nodes[subgraph_index.0].input_pins()[1]
            .from()
            .expect("auxiliary pin should be plugged with magenta");
        assert!(matches!(
            parent.nodes[aux_from.node.0],
            IrNode::FlatColor(_)
        ));

        // The primary pin is still unplugged; lowering errors until it is wired.
        parent.set_output(subgraph);
        assert!(lower(&parent).is_err());
        let path = parent.add_node(IrnConstant::new(PathValue::new("dummy.png")));
        let mut load_image = IrnLoadImage::new(false);
        load_image.path.connect_raw(path);
        let primary = parent.add_node(load_image);
        parent.wire(subgraph, 0, primary);
        assert!(lower(&parent).is_ok());
    }
}
