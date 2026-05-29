//! UBO and per-pass runtime-node construction for an ISF shader.
//!
//! - `create_ubo_node` writes the main UBO once, with field offsets pulled from
//!   the fragment shader's naga module (the UBO struct survives the GLSL -> naga
//!   translation, so naga's struct member offsets are authoritative).
//! - `create_render_size_ubo_nodes` deduplicates passes that share a
//!   `(WIDTH, HEIGHT)` expression pair: one RENDERSIZE UBO node per distinct pair.
//! - `create_pass_nodes` walks the passes top-down, building the two bind groups
//!   each pass needs (shared = main UBO and input images, per-pass = RENDERSIZE
//!   UBO and named buffer textures) and threading named-buffer reads through
//!   subsequent passes. See post-mortems 31 and 33.

use super::compile::{CompiledPasses, NamedBuffer};
use super::parse as isf;
use crate::error::*;
use crate::glsl::{naga_module_to_wgsl, ubo_layout};
use runtime_desc::prelude::*;
use runtime_desc::wgpu;
use std::borrow::Cow;
use std::collections::HashMap;
use variables::prelude::*;

pub(super) const UBO_NAME: &str = "_coollab_UniformBufferObject";

pub(super) fn create_ubo_node(
    isf_name: &str,
    module: &naga::Module,
    uniforms: &mut Vec<UniformDesc>,
    graph_desc: &mut RuntimeGraphDesc,
) -> RuntimeNodeIndex {
    let layout = ubo_layout(module, UBO_NAME);
    for (uniform, offset) in uniforms.iter_mut().zip(layout.offsets.iter()) {
        uniform.offset = *offset;
    }
    graph_desc.add_node(RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
        label: Some(format!("Uniforms ({isf_name})")),
        size: layout.size,
        uniforms: std::mem::take(uniforms),
    }))
}

/// Groups passes by their render size expression pair and creates one RENDERSIZE UBO node per distinct pair.
/// Returns a map from expression pair key to the RuntimeNodeIndex of the RENDERSIZE UBO node.
pub(super) fn create_render_size_ubo_nodes(
    isf_name: &str,
    passes: &[isf::Pass],
    var_name_in_code_to_var_id: &HashMap<String, VariableId>,
    graph_desc: &mut RuntimeGraphDesc,
) -> HashMap<(Option<String>, Option<String>), RuntimeNodeIndex> {
    let mut render_size_ubo_nodes: HashMap<(Option<String>, Option<String>), RuntimeNodeIndex> =
        HashMap::new();

    for pass in passes {
        let key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        if render_size_ubo_nodes.contains_key(&key) {
            continue;
        }

        let render_size_desc = build_render_size_desc(pass, var_name_in_code_to_var_id);
        let label = match (&pass.WIDTH, &pass.HEIGHT) {
            (Some(w), Some(h)) => format!("RENDERSIZE ({w}, {h}) ({isf_name})"),
            _ => format!("RENDERSIZE ({isf_name})"),
        };
        let node_idx = graph_desc.add_node(RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
            label: Some(label),
            size: 8,
            uniforms: vec![UniformDesc {
                offset: 0,
                source: UniformSourceDesc::RenderSize(render_size_desc),
            }],
        }));
        render_size_ubo_nodes.insert(key, node_idx);
    }

    render_size_ubo_nodes
}

fn build_render_size_desc(
    pass: &isf::Pass,
    var_name_in_code_to_var_id: &HashMap<String, VariableId>,
) -> RenderSizeDesc {
    let mut depends_on_render_size = false;
    let mut referenced_variables = Vec::new();

    // None means "use render_size for that dimension" -> depends on render_size
    if pass.WIDTH.is_none() || pass.HEIGHT.is_none() {
        depends_on_render_size = true;
    }

    for expr in [&pass.WIDTH, &pass.HEIGHT].into_iter().flatten() {
        let (depends, names_in_expression) = extract_variables_used_in_expression(expr);
        if depends {
            depends_on_render_size = true;
        }
        for name_in_expression in names_in_expression {
            if referenced_variables
                .iter()
                .any(|var: &VariableToInject| var.name_in_expression == name_in_expression)
            {
                continue;
            }
            let variable_id = var_name_in_code_to_var_id
                .get(&name_in_expression)
                .cloned()
                .unwrap(); // TODO(ISF) should return an error: the ISF author used a variable that was not declared in INPUT
            referenced_variables.push(VariableToInject {
                name_in_expression,
                blackboard_id: variable_id,
            });
        }
    }

    RenderSizeDesc {
        width: pass.WIDTH.clone(),
        height: pass.HEIGHT.clone(),
        variables: referenced_variables,
        depends_on_render_size,
    }
}

/// Scans an ISF expression string for `$identifier` patterns and classifies them.
/// Returns (depends_on_render_size, expression_names) where expression_names are the
/// ISF NAMEs referenced via `$` (excluding WIDTH/HEIGHT).
fn extract_variables_used_in_expression(expression: &str) -> (bool, Vec<String>) {
    let mut depends_on_render_size = false;
    let mut names_in_expression = Vec::new();
    let mut chars = expression.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '$' {
            let mut name = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_alphanumeric() || next == '_' {
                    name.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if !name.is_empty() {
                if name == "WIDTH" || name == "HEIGHT" {
                    depends_on_render_size = true;
                } else if !names_in_expression.contains(&name) {
                    names_in_expression.push(name);
                }
            }
        }
    }
    (depends_on_render_size, names_in_expression)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_pass_nodes(
    isf_name: &str,
    passes: &[isf::Pass],
    compiled_passes: CompiledPasses,
    vertex_count: u32,
    named_buffers: &[NamedBuffer],
    shared_image_entries: &[BindGroupEntryDesc],
    bind_group_layouts: &[BindGroupLayoutDesc],
    ubo_node_idx: Option<&RuntimeNodeIndex>,
    render_size_ubo_nodes: &HashMap<(Option<String>, Option<String>), RuntimeNodeIndex>,
    var_name_in_code_to_var_id: &HashMap<String, VariableId>,
    graph_desc: &mut RuntimeGraphDesc,
) -> Result<RuntimeNodeIndex> {
    // Initialize sources: persistent buffers always read from their PingPongRead side.
    // Transient buffers are not inserted yet - they use a Dummy color (magenta) until the pass that writes them.
    let mut named_buffer_sources: HashMap<String, Texture2dSourceDesc> = HashMap::new();
    for buffer in named_buffers {
        if let Some(resource_idx) = &buffer.persistent_resource_idx {
            named_buffer_sources.insert(
                buffer.name.clone(),
                Texture2dSourceDesc::PingPongRead {
                    resource_index: *resource_idx,
                },
            );
        }
    }

    let is_multi_pass = passes.len() > 1;
    let mut output_node_index: Option<RuntimeNodeIndex> = None;
    for (pass_index, ((pass, fragment_module), vertex_module)) in passes
        .iter()
        .zip(compiled_passes.fragment_modules)
        .zip(compiled_passes.vertex_modules)
        .enumerate()
    {
        // Build 2 bind groups per pass:
        // Group 0 (shared): main UBO (if any) + imported/input images
        let mut shared_entries = Vec::new();
        if let Some(ubo_node_idx) = ubo_node_idx {
            shared_entries.push(BindGroupEntryDesc::UniformBuffer {
                node_index: *ubo_node_idx,
            });
        }
        shared_entries.extend(shared_image_entries.iter().cloned());

        // Group 1 (per-pass): RENDERSIZE UBO + named buffer textures
        let render_size_key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        let mut per_pass_entries = vec![BindGroupEntryDesc::UniformBuffer {
            node_index: render_size_ubo_nodes[&render_size_key],
        }];
        for buffer in named_buffers {
            let source = named_buffer_sources
                .get(&buffer.name)
                .cloned()
                .unwrap_or(Texture2dSourceDesc::rgba(1., 0., 1., 1.));
            // Persistent buffers at render size are read pixel-for-pixel, so Nearest avoids
            // interpolation artifacts (e.g. video_snake.fs blurriness). Buffers with a custom size
            // need Linear for proper scaling (e.g. MultiPassRendering at $WIDTH/16).
            let filter = if buffer.persistent_resource_idx.is_some() && !buffer.has_custom_size {
                wgpu::FilterMode::Nearest
            } else {
                wgpu::FilterMode::Linear
            };
            per_pass_entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
                source,
                filter,
            }));
        }

        let bind_groups = vec![
            BindGroupDesc {
                entries: shared_entries,
            },
            BindGroupDesc {
                entries: per_pass_entries,
            },
        ];

        // Determine output target, format, and size
        let output_format = match &pass.TARGET {
            Some(target) => {
                named_buffers
                    .iter()
                    .find(|b| b.name == *target)
                    .expect("Named buffer not found")
                    .format
            }
            None => super::compile::pass_output_format(pass),
        };
        let output_target = match &pass.TARGET {
            Some(target) => match named_buffers
                .iter()
                .find(|b| b.name == *target)
                .expect("Named buffer not found")
                .persistent_resource_idx
            {
                Some(ref resource_idx) => OutputTargetDesc::PingPongWrite {
                    resource_index: *resource_idx,
                },
                None => OutputTargetDesc::TransientTexture,
            },
            None => OutputTargetDesc::TransientTexture,
        };

        // Build output size desc
        let output_size = build_render_size_desc(pass, var_name_in_code_to_var_id);

        // Create the shader node
        let label = if is_multi_pass {
            let target_suffix = pass
                .TARGET
                .as_ref()
                .map(|t| format!(" ({t})"))
                .unwrap_or_default();
            format!("'{isf_name}' Pass {pass_index}{target_suffix}")
        } else {
            format!("'{isf_name}'")
        };
        let node_idx =
            graph_desc.add_node(RuntimeNodeDesc::RenderPass(Box::new(RtnRenderPassDesc {
                label: Some(label),
                pipeline: RenderPipelineDesc {
                    vertex_source: ShaderSource::Wgsl(Cow::Owned(naga_module_to_wgsl(
                        &vertex_module,
                    )?)), // TODO(ISF) switch back to ShaderSource::Naga once our naga fixes are merged upstream and we can use the same naga version everywhere
                    vertex_entry_point: Some("main"),
                    vertex_count,
                    fragment_source: ShaderSource::Wgsl(Cow::Owned(naga_module_to_wgsl(
                        &fragment_module,
                    )?)), // TODO(ISF) switch back to ShaderSource::Naga once our naga fixes are merged upstream and we can use the same naga version everywhere// TODO(ISF) if naga changes their serialization it will break us which is annoying. Also for portability, if someone else wants to write a runtime it's not nice to force them to use naga. Probably the compiler needs to choose: when in the editor using naga::Ir is fine, but when saving the exported file we should use wgsl (or glsl)
                    fragment_entry_point: Some("main"),
                    bind_group_layouts: bind_group_layouts.to_vec(),
                },
                bind_groups,
                output_target,
                output_format,
                output_size,
            })));

        // Update named buffer sources for subsequent passes.
        // Both persistent and transient buffers use RuntimeNode here to create
        // a dependency edge ensuring correct execution order.
        // See `31-Persistent Buffer Multipass Ordering.md`
        if let Some(target) = &pass.TARGET {
            named_buffer_sources.insert(
                target.clone(),
                Texture2dSourceDesc::RuntimeNode { index: node_idx },
            );
        }

        output_node_index = Some(node_idx);
    }

    let output_node_index = output_node_index.ok_or("ISF must have at least one pass")?;

    // If the output pass has a custom render size, inject a Resize node to guarantee
    // the graph outputs an image at the requested render_size.
    // See `33-Resize Node in RuntimeGraph.md`
    let last_pass = passes.last().ok_or("ISF must have at least one pass")?;
    let has_custom_output_size = last_pass.WIDTH.is_some() || last_pass.HEIGHT.is_some();
    if has_custom_output_size {
        let resize_node_idx = graph_desc.add_node(RuntimeNodeDesc::ResizeToRenderSize(
            RtnResizeToRenderSizeDesc {
                label: Some(format!("'{isf_name}' Resize to render size")),
                input_node: output_node_index,
                behaviour: ResizeBehaviour {
                    placement: ResizePlacement::Fit,
                    filter: ResizeFilter::Linear,
                },
            },
        ));
        return Ok(resize_node_idx);
    }

    Ok(output_node_index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_render_size_variables_picks_up_width_height() {
        let (depends, vars) = extract_variables_used_in_expression("$WIDTH/2");
        assert!(depends);
        assert!(vars.is_empty());
    }

    #[test]
    fn extract_render_size_variables_picks_up_named_vars() {
        let (depends, vars) = extract_variables_used_in_expression("$scale * 2");
        assert!(!depends);
        assert_eq!(vars, vec!["scale"]);
    }

    #[test]
    fn extract_render_size_variables_dedupes_repeats() {
        let (_, vars) = extract_variables_used_in_expression("$scale * $scale + $offset");
        assert_eq!(vars, vec!["scale", "offset"]);
    }

    #[test]
    fn extract_render_size_variables_mixed() {
        let (depends, vars) = extract_variables_used_in_expression("floor($WIDTH/$scale)");
        assert!(depends);
        assert_eq!(vars, vec!["scale"]);
    }

    #[test]
    fn extract_render_size_variables_no_dollars() {
        let (depends, vars) = extract_variables_used_in_expression("floor(1.0 + 2.0)");
        assert!(!depends);
        assert!(vars.is_empty());
    }
}
