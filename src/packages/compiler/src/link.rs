//! Linker: combines `CompiledModule`s into a final `RuntimeGraphDesc` the
//! runtime can execute. Each input module gets instantiated as one
//! `RuntimeNodeDesc::Subgraph` node in a parent graph, with explicit
//! per-pin wiring. The magenta debug fallback for genuinely-unwired pins
//! is applied as the last step (`finalize_for_runtime`), not inside the
//! compiler or the runtime. Background in `71-Compiled Module and Linker.md`.

use crate::compiled_module::{CompiledModule, ModuleSignature};
use crate::error::*;
use runtime_desc::prelude::*;

/// Chain a sequence of modules into a single Generator module. The first
/// module must be a `Generator`; subsequent modules must be `Modifier`s
/// whose `input_image_pin` gets wired to the previous subgraph's output.
/// `Transition` and `Generator` mid-chain are configuration mistakes and
/// produce `Err`.
///
/// Auxiliary image pins on inner modules are left unwired -- they get the
/// magenta debug fallback at `finalize_for_runtime` time (or, in the future,
/// editor-UI-driven wiring).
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

    let mut parent = RuntimeGraphDesc::default();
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

    parent.set_output_node_index(previous_output);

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
    parent: &mut RuntimeGraphDesc,
    upstream: RuntimeNodeIndex,
    modifiers: impl IntoIterator<Item = CompiledModule>,
) -> Result<RuntimeNodeIndex> {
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
    parent: &mut RuntimeGraphDesc,
    previous_output: RuntimeNodeIndex,
    module: CompiledModule,
    input_image_pin: usize,
    context_label: &str,
) -> Result<RuntimeNodeIndex> {
    let module_label = module.label.clone();
    let subgraph_node = wrap_module_as_subgraph(parent, module);
    wire_input_pin(parent, subgraph_node, input_image_pin, previous_output)
        .map_err(|error| format!("{context_label}: while wiring '{module_label}': {error}"))?;
    Ok(subgraph_node)
}

/// Set a single input pin's source on an existing `Subgraph` node in the
/// parent graph. Errors if the named node isn't a Subgraph or if `pin_index`
/// is out of range. The linker functions use this; UIs that wire auxiliary
/// pins will also use it.
pub fn wire_input_pin(
    parent: &mut RuntimeGraphDesc,
    subgraph_node: RuntimeNodeIndex,
    pin_index: usize,
    source: RuntimeNodeIndex,
) -> Result<()> {
    let node = parent.nodes.get_mut(subgraph_node.0).ok_or_else(|| {
        format!(
            "wire_input_pin: subgraph node N{} out of bounds",
            subgraph_node.0
        )
    })?;
    let RuntimeNodeDesc::Subgraph(subgraph_desc) = node else {
        return Err(format!(
            "wire_input_pin: node N{} is not a Subgraph node",
            subgraph_node.0
        )
        .into());
    };
    let pin_count = subgraph_desc.input_pin_sources.len();
    let slot = subgraph_desc
        .input_pin_sources
        .get_mut(pin_index)
        .ok_or_else(|| {
            format!(
                "wire_input_pin: pin {pin_index} out of bounds on subgraph N{} (has {pin_count} pins)",
                subgraph_node.0,
            )
        })?;
    *slot = Some(source);
    Ok(())
}

/// Resolve a batch of `InputPin` references in a *leaf* module's graph in
/// one walk. Each entry `sources[i]` corresponds to the pin at
/// `graph.input_pins[i]`: `Some(source_node)` rewrites that pin's
/// bind-group references to point at the runtime node; `None` leaves the
/// pin alone (a later `finalize_for_runtime` will magenta-fill it).
///
/// Use this when the module is being driven directly as a top-level graph
/// (tests, single-ISF previews) -- it skips the Subgraph-wrapper layer
/// and the parent-side `input_pin_sources` plumbing. Does not modify
/// `graph.input_pins`; `finalize_for_runtime` clears it at the end.
pub fn resolve_input_pins_in_module_graph(
    graph: &mut RuntimeGraphDesc,
    sources: &[Option<RuntimeNodeIndex>],
) -> Result<()> {
    if sources.len() != graph.input_pins.len() {
        return Err(format!(
            "resolve_input_pins_in_module_graph: sources slice has {sources_len} entries, graph has {pin_count} pins",
            sources_len = sources.len(),
            pin_count = graph.input_pins.len(),
        )
        .into());
    }
    for_each_texture_source_mut(graph, |source| {
        if let Texture2dSourceDesc::InputPin { pin_index } = source
            && let Some(target) = sources.get(*pin_index).and_then(|s| *s)
        {
            *source = Texture2dSourceDesc::RuntimeNode { index: target };
        }
    });
    Ok(())
}

/// Final step before handing a graph to the Runtime. Unwired `InputPin`
/// references become the magenta `FlatColor` debug signal; wired ones inside
/// subgraphs are rewritten to `RuntimeNode` refs pointing at freshly-emitted
/// `RtnGraphInput` source nodes. See `84-Pure Node Inputs.md`.
pub fn finalize_for_runtime(module: CompiledModule) -> RuntimeGraphDesc {
    let mut graph = module.graph;
    finalize_nested_subgraphs(&mut graph);
    emit_graph_inputs_in_subgraphs(&mut graph);
    magenta_fill_top_level_pins(&mut graph);
    graph
}

/// Wired pins are left alone -- the runtime resolves them at execution time by
/// injecting parent node outputs into `ctx.input_pins`. Does NOT touch
/// `graph`'s own `input_pins` (that's a top-level decision; see
/// `magenta_fill_top_level_pins`).
fn finalize_nested_subgraphs(graph: &mut RuntimeGraphDesc) {
    for node in graph.nodes.iter_mut() {
        let RuntimeNodeDesc::Subgraph(subgraph_desc) = node else {
            continue;
        };
        let unwired_pins: Vec<usize> = subgraph_desc
            .input_pin_sources
            .iter()
            .enumerate()
            .filter_map(|(pin_index, source)| source.is_none().then_some(pin_index))
            .collect();
        if !unwired_pins.is_empty() {
            for_each_texture_source_mut(&mut subgraph_desc.graph, |source| {
                if let Texture2dSourceDesc::InputPin { pin_index } = source
                    && unwired_pins.contains(pin_index)
                {
                    *source = Texture2dSourceDesc::rgba(1.0, 0.0, 1.0, 1.0);
                }
            });
        }
        finalize_nested_subgraphs(&mut subgraph_desc.graph);
    }
}

/// Replace wired `InputPin` references inside nested subgraphs with
/// `RuntimeNode` refs to freshly-emitted `RtnGraphInput` source nodes. Must
/// run after `finalize_nested_subgraphs` so only wired pins remain — slot
/// numbering matches the runtime gather's `input_pin_sources.iter().flatten()`
/// order. See `84-Pure Node Inputs.md`.
fn emit_graph_inputs_in_subgraphs(graph: &mut RuntimeGraphDesc) {
    for node in graph.nodes.iter_mut() {
        if let RuntimeNodeDesc::Subgraph(subgraph_desc) = node {
            // Recurse before we add nodes to this subgraph's inner graph.
            emit_graph_inputs_in_subgraphs(&mut subgraph_desc.graph);

            let mut pin_to_graph_input_node: Vec<(usize, RuntimeNodeIndex)> = Vec::new();
            let mut next_slot = 0usize;
            for (pin_index, source) in subgraph_desc.input_pin_sources.iter().enumerate() {
                if source.is_some() {
                    let node_idx = subgraph_desc
                        .graph
                        .add_node(RuntimeNodeDesc::GraphInput { slot: next_slot });
                    pin_to_graph_input_node.push((pin_index, node_idx));
                    next_slot += 1;
                }
            }

            for_each_texture_source_mut(&mut subgraph_desc.graph, |source| {
                if let Texture2dSourceDesc::InputPin { pin_index } = source
                    && let Some(&(_, graph_input_idx)) = pin_to_graph_input_node
                        .iter()
                        .find(|(p, _)| p == pin_index)
                {
                    *source = Texture2dSourceDesc::RuntimeNode {
                        index: graph_input_idx,
                    };
                }
            });
        }
    }
}

/// Only call on a *top-level* graph -- a Subgraph's inner graph keeps its pins
/// so the runtime can inject parent values for the ones that were wired.
fn magenta_fill_top_level_pins(graph: &mut RuntimeGraphDesc) {
    if graph.input_pins.is_empty() {
        return;
    }
    for_each_texture_source_mut(graph, |source| {
        if matches!(source, Texture2dSourceDesc::InputPin { .. }) {
            *source = Texture2dSourceDesc::rgba(1.0, 0.0, 1.0, 1.0);
        }
    });
    graph.input_pins.clear();
}

/// Drains the module's Blackboard variables into `parent.variables` and
/// allocates `input_pin_sources` as all-`None` -- linker callers then
/// `wire_input_pin` the ones they know about; the rest get magenta-filled at
/// `finalize_for_runtime`.
fn wrap_module_as_subgraph(
    parent: &mut RuntimeGraphDesc,
    module: CompiledModule,
) -> RuntimeNodeIndex {
    let pin_count = module.graph.input_pins.len();
    let label = Some(module.label);
    let mut graph = module.graph;

    debug_assert!(
        graph.output_node_index.is_some(),
        "wrap_module_as_subgraph: module's graph has no output_node_index set"
    );

    // Blackboard variables live at the top-level Blackboard, not inside the
    // subgraph's own graph (the runtime reads them via shared.variables, not
    // from the subgraph's variables list). Drain to avoid double-registration.
    parent.variables.append(&mut graph.variables);

    parent.add_node(RuntimeNodeDesc::Subgraph(Box::new(RtnSubgraphDesc {
        label,
        graph,
        input_pin_sources: vec![None; pin_count],
    })))
}

/// Visits every `Texture2dSourceDesc` across all RenderPass bind groups.
fn for_each_texture_source_mut(
    graph: &mut RuntimeGraphDesc,
    mut callback: impl FnMut(&mut Texture2dSourceDesc),
) {
    for node in graph.nodes.iter_mut() {
        if let RuntimeNodeDesc::RenderPass(pass) = node {
            for bind_group in &mut pass.bind_groups {
                for entry in &mut bind_group.entries {
                    if let BindGroupEntryDesc::Texture2d(tex_desc) = entry {
                        callback(&mut tex_desc.source);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::PathValue;

    fn empty_generator(label: &str) -> CompiledModule {
        let mut graph = RuntimeGraphDesc::default();
        // The linker requires `output_node_index` to be set; add a dummy node.
        let idx = graph.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
            label: Some(label.to_owned()),
            path: Source::Constant(PathValue::new("dummy.png")),
            is_hot_reloaded: false,
        }));
        graph.set_output_node_index(idx);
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
        module.graph.add_input_pin("primary".to_owned());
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
        assert!(module.graph.output_node_index.is_some());
    }

    #[test]
    fn link_chain_generator_plus_modifier_links() {
        let module = link_chain(vec![empty_generator("gen"), modifier("mod", 0)]).unwrap();
        assert!(matches!(module.signature, ModuleSignature::Generator));
        // Two subgraph nodes were created in the parent graph.
        assert_eq!(module.graph.nodes.len(), 2);
        // The output is the last appended subgraph.
        let output = module.graph.output_node_index.expect("expected output set");
        assert_eq!(output.0, 1);
    }

    #[test]
    fn link_modifier_chain_onto_rejects_generator() {
        let mut parent = RuntimeGraphDesc::default();
        let upstream = parent.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
            label: None,
            path: Source::Constant(PathValue::new("dummy.png")),
            is_hot_reloaded: false,
        }));
        let result = link_modifier_chain_onto(&mut parent, upstream, vec![empty_generator("oops")]);
        assert!(result.is_err());
    }

    #[test]
    fn wire_input_pin_errors_on_out_of_bounds_node() {
        let mut parent = RuntimeGraphDesc::default();
        let bogus_node = RuntimeNodeIndex(999);
        let source = RuntimeNodeIndex(0);
        let result = wire_input_pin(&mut parent, bogus_node, 0, source);
        assert!(result.is_err());
    }

    #[test]
    fn wire_input_pin_errors_when_node_is_not_subgraph() {
        let mut parent = RuntimeGraphDesc::default();
        let idx = parent.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
            label: None,
            path: Source::Constant(PathValue::new("dummy.png")),
            is_hot_reloaded: false,
        }));
        let source = RuntimeNodeIndex(0);
        let result = wire_input_pin(&mut parent, idx, 0, source);
        assert!(result.is_err());
    }

    #[test]
    fn resolve_input_pins_in_module_graph_validates_length() {
        let mut graph = RuntimeGraphDesc::default();
        graph.add_input_pin("pin0".to_owned());
        // Empty sources slice, but graph has 1 pin.
        let result = resolve_input_pins_in_module_graph(&mut graph, &[]);
        assert!(result.is_err());
    }

    #[test]
    fn finalize_for_runtime_clears_top_level_input_pins() {
        let mut module = empty_generator("gen");
        module.graph.add_input_pin("foo".to_owned());
        let graph = finalize_for_runtime(module);
        assert!(graph.input_pins.is_empty());
    }
}
