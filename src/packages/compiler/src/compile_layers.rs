use crate::compile_isf::{CompiledIsfInfo, compile_isf};
use crate::error::*;
use runtime_desc::prelude::*;
use std::path::Path;

// TODO(Layers) code review this

/// Source data for one layer in a layer stack.
pub struct LayerSource<'a> {
    pub path_to_folder: &'a Path,
    pub content: &'a str,
    pub name: &'a str,
}

/// Compile multiple layers into a single RuntimeGraphDesc.
/// Layer 0 is the base generator; subsequent layers are post-process effects whose
/// `inputImage` pin gets wired to the previous layer's output.
pub fn compile_layers(
    layers: &[LayerSource],
    graph_desc: &mut RuntimeGraphDesc,
) -> Result<CompiledIsfInfo> {
    debug_assert!(!layers.is_empty());

    let mut all_variables = Vec::new();
    let mut last_output: Option<RuntimeNodeIndex> = None;

    for layer in layers {
        let info = compile_isf(layer.path_to_folder, layer.content, layer.name, graph_desc)?;

        // Wire inputImage pins to the previous layer's output
        if let Some(previous_output) = last_output {
            resolve_input_pins(graph_desc, previous_output);
        }

        all_variables.extend(info.variables);
        last_output = Some(info.output_node_index);
    }

    let output_node_index = last_output.unwrap(); // Safe: layers is non-empty (debug_assert above)
    Ok(CompiledIsfInfo {
        output_node_index,
        variables: all_variables,
        input_pins: Vec::new(), // All pins resolved, none left for the caller
    })
}

/// Replace InputPin entries in bind groups with RuntimeNode references to the given source node.
/// This is how the output of one layer becomes the input of the next.
pub fn resolve_input_pins(graph_desc: &mut RuntimeGraphDesc, source_node: RuntimeNodeIndex) {
    for node_desc in &mut graph_desc.nodes {
        if let RuntimeNodeDesc::RenderPass(pass) = node_desc {
            for bind_group in &mut pass.bind_groups {
                for entry in &mut bind_group.entries {
                    if let BindGroupEntryDesc::Texture2d(tex_desc) = entry
                        && matches!(tex_desc.source, Texture2dSourceDesc::InputPin { .. })
                    {
                        tex_desc.source = Texture2dSourceDesc::RuntimeNode { index: source_node };
                    }
                }
            }
        }
    }
    graph_desc.input_pins.clear();
}
