//! UBO and per-pass runtime-node construction for an ISF shader.

use super::compile::{CompiledPasses, NamedBuffer, SharedImageEntry};
use super::parse as isf;
use crate::glsl::naga_module_to_wgsl;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use std::collections::HashMap;
use utils::Result;
use values::prelude::*;
use variables::prelude::*;

pub(super) const UBO_NAME: &str = "_coollab_UniformBufferObject";

pub(super) fn create_ubo_node(
    isf_name: &str,
    uniforms: &mut Vec<ErasedValuePin>,
    graph: &mut IrnGraph,
) -> IrPinRef {
    // The std140 byte layout (offsets + size) is computed by the backend at
    // lowering; this node just holds the value pins.
    graph
        .add_node(IrnUniformBuffer {
            label: Some(format!("Uniforms ({isf_name})")),
            uniforms: std::mem::take(uniforms),
        })
        .into()
}

/// The shared per-`(WIDTH, HEIGHT)` render-size nodes: the `IrnRenderSizeExpression`
/// producer (an `ImageSize`, feeding each pass's `render_size`) and the RENDERSIZE
/// UBO node (a `vec2`, plugged into the per-pass bind group).
type RenderSizeNodes = (OutputPin<dtype::ImageSize>, IrPinRef);

/// Deduplicates passes that share a `(WIDTH, HEIGHT)` expression pair: one
/// `IrnRenderSizeExpression` + RENDERSIZE UBO per distinct pair, keyed by that pair
/// in the returned map. The single expression node feeds both the UBO and every
/// sharing pass's render size, so the expression is evaluated once per frame, not
/// twice. See `100-Render Pass Output Size Pin.md`.
pub(super) fn create_render_size_ubo_nodes(
    isf_name: &str,
    passes: &[isf::Pass],
    var_name_in_code_to_var_id: &HashMap<String, VariableId>,
    graph: &mut IrnGraph,
    ctx: &IrConstructionCtx,
) -> HashMap<(Option<String>, Option<String>), RenderSizeNodes> {
    let mut render_size_ubo_nodes: HashMap<(Option<String>, Option<String>), RenderSizeNodes> =
        HashMap::new();

    for pass in passes {
        let key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        if render_size_ubo_nodes.contains_key(&key) {
            continue;
        }

        let label = match (&pass.WIDTH, &pass.HEIGHT) {
            (Some(w), Some(h)) => format!("RENDERSIZE ({w}, {h}) ({isf_name})"),
            _ => format!("RENDERSIZE ({isf_name})"),
        };
        let render_size_expr = build_render_size(pass, var_name_in_code_to_var_id, graph, ctx);
        let render_size_producer = graph.add_node(IrnRenderSizeExpression {
            label: Some(label.clone()),
            render_size: render_size_expr,
        });
        // The producer is an `ImageSize` (ivec2); the ISF `RENDERSIZE` uniform is a
        // float `vec2` per spec, so convert.
        let mut convert = IrnConvert::<dtype::ImageSize, dtype::Vec2>::new();
        convert.input.connect(render_size_producer);
        let render_size_as_vec2 = graph.add_node(convert);
        let mut pin = ErasedValuePin::new("RENDERSIZE", DataType::Vec2);
        pin.set_from(Some(render_size_as_vec2.into()));
        let ubo = graph.add_node(IrnUniformBuffer {
            label: Some(label),
            uniforms: vec![pin],
        });
        render_size_ubo_nodes.insert(key, (render_size_producer.output_pin(), ubo.into()));
    }

    render_size_ubo_nodes
}

/// Builds the IR render-size expression, wiring an `IrnRenderSize` source into
/// the render-size pin (when `$WIDTH`/`$HEIGHT` or a `None` dimension needs it)
/// and an `IrnVariable` source into one pin per referenced `$name`.
fn build_render_size(
    pass: &isf::Pass,
    var_name_in_code_to_var_id: &HashMap<String, VariableId>,
    graph: &mut IrnGraph,
    ctx: &IrConstructionCtx,
) -> IrRenderSize {
    // None means "use render_size for that dimension" -> needs the render-size pin
    let mut depends_on_render_size = pass.WIDTH.is_none() || pass.HEIGHT.is_none();
    let mut variables: Vec<IrRenderSizeVariable> = Vec::new();

    for expr in [&pass.WIDTH, &pass.HEIGHT].into_iter().flatten() {
        let (depends, names_in_expression) = extract_variables_used_in_expression(expr);
        if depends {
            depends_on_render_size = true;
        }
        for name_in_expression in names_in_expression {
            if variables
                .iter()
                .any(|variable| variable.name_in_expression == name_in_expression)
            {
                continue;
            }
            let variable_id = var_name_in_code_to_var_id
                .get(&name_in_expression)
                .cloned()
                .unwrap(); // TODO(ISF) should return an error: the ISF author used a variable that was not declared in INPUT
            let data_type = variable_data_type(ctx, &variable_id);
            let producer = graph.add_variable_node(variable_id, data_type);
            let mut pin = ErasedValuePin::new(name_in_expression.clone(), data_type);
            pin.set_from(Some(producer));
            variables.push(IrRenderSizeVariable {
                name_in_expression,
                pin,
            });
        }
    }

    let render_size = depends_on_render_size.then(|| {
        let mut pin = IrInputPin::new("render_size");
        pin.connect(graph.add_node(IrnRenderSize));
        pin
    });

    IrRenderSize {
        width: pass.WIDTH.clone(),
        height: pass.HEIGHT.clone(),
        render_size,
        variables,
    }
}

/// The data type of an already-registered blackboard variable, for typing the
/// `IrnVariable` source feeding a render-size expression.
fn variable_data_type(ctx: &IrConstructionCtx, id: &VariableId) -> DataType {
    ctx.variables()
        .iter()
        .find(|(variable_id, _)| variable_id == id)
        .map(|(_, variable)| DataType::of_value(&variable.value.to_value()))
        .unwrap_or(DataType::Float) // TODO(ISF) error if the variable isn't registered
}

/// Returns `(depends_on_render_size, expression_names)`: `$WIDTH`/`$HEIGHT` set the
/// bool, every other `$NAME` goes into the list.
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
    shared_image_entries: &[SharedImageEntry],
    ubo_node: Option<&IrPinRef>,
    render_size_ubo_nodes: &HashMap<(Option<String>, Option<String>), RenderSizeNodes>,
    graph: &mut IrnGraph,
) -> Result<IrPinRef> {
    // Seed the named-buffer read sources. A persistent buffer reads last frame
    // from its frame history (seeded here). A transient buffer is filled in as
    // its writing pass is built (below); until then it has no source.
    //
    // The two have different "not written yet" fallbacks, deliberately:
    //  - persistent, frame-0 warmup (ring miss) -> transparent, the expected ISF
    //    cleared-buffer start (an everyday correct state);
    //  - transient, read by a pass before the pass that writes it this frame ->
    //    magenta (below), a debug signal that a TARGET is read out of order.
    let mut named_buffer_sources: HashMap<String, IrPinRef> = HashMap::new();
    for buffer in named_buffers {
        if let Some(history_id) = buffer.persistent_history_id {
            let mut read = IrnFrameHistoryRead::new(history_id, transparent_fallback_graph());
            read.input_pins
                .frames_ago
                .connect(graph.add_node(IrnConstant::new(IntValue(1))));
            let source = graph.add_node(read);
            named_buffer_sources.insert(buffer.name.clone(), source.into());
        }
    }
    // The magenta debug fallback for transient buffers read before being
    // written. Created lazily and reused (source nodes fold at lowering).
    let mut magenta: Option<IrPinRef> = None; // TODO remove

    let is_multi_pass = passes.len() > 1;
    let mut output_node: Option<IrPinRef> = None;
    for (pass_index, ((pass, fragment_module), vertex_module)) in passes
        .iter()
        .zip(compiled_passes.fragment_modules)
        .zip(compiled_passes.vertex_modules)
        .enumerate()
    {
        // Each bind-group entry holds its input pin directly, plugged into the
        // producer that feeds it.
        // Build 2 bind groups per pass:
        // Group 0 (shared): main UBO (if any) + imported/input images
        let mut shared_entries = Vec::new();
        if let Some(ubo_node) = ubo_node {
            shared_entries.push(IrBindGroupEntry::uniform_buffer(*ubo_node));
        }
        for entry in shared_image_entries {
            shared_entries.push(IrBindGroupEntry::texture_2d(entry.producer, entry.filter));
        }

        // Group 1 (per-pass): RENDERSIZE UBO + named buffer textures
        let render_size_key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        let (render_size_producer, render_size_ubo) = render_size_ubo_nodes[&render_size_key];
        let mut per_pass_entries = vec![IrBindGroupEntry::uniform_buffer(render_size_ubo)];
        for buffer in named_buffers {
            let producer = match named_buffer_sources.get(&buffer.name) {
                Some(node) => *node,
                None => *magenta.get_or_insert_with(|| {
                    let color = graph.add_node(IrnConstant::new(ColorValue {
                        r: 1.,
                        g: 0.,
                        b: 1.,
                        a: 1.,
                    }));
                    let mut flat_color = IrnFlatColor::default();
                    flat_color.input_pins.color.connect_raw(color);
                    flat_color
                        .input_pins
                        .size
                        .connect(graph.add_node(IrnRenderSize));
                    graph.add_node(flat_color).into()
                }),
            };
            // Persistent buffers at render size are read pixel-for-pixel, so Nearest avoids
            // interpolation artifacts (e.g. video_snake.fs blurriness). Buffers with a custom size
            // need Linear for proper scaling (e.g. MultiPassRendering at $WIDTH/16).
            let filter = if buffer.persistent_history_id.is_some() && !buffer.has_custom_size {
                wgpu::FilterMode::Nearest
            } else {
                wgpu::FilterMode::Linear
            };
            per_pass_entries.push(IrBindGroupEntry::texture_2d(producer, filter));
        }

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
        let bind_groups = vec![
            IrBindGroup {
                entries: shared_entries,
            },
            IrBindGroup {
                entries: per_pass_entries,
            },
        ];

        // TODO(ISF) switch the shader code from WGSL to ShaderSource::Naga (or keep
        // GLSL) once our naga fork is bumped to match wgpu's naga version, so we
        // don't force a naga dependency on other runtimes and avoid the WGSL roundtrip.
        let vertex_shader = make_wgsl_shader_node(
            graph,
            naga_module_to_wgsl(&vertex_module)?,
            ShaderStage::Vertex,
        );
        let fragment_shader = make_wgsl_shader_node(
            graph,
            naga_module_to_wgsl(&fragment_module)?,
            ShaderStage::Fragment,
        );
        let bind_group_layouts = bind_groups.iter().map(IrBindGroup::layout).collect();
        let mut pipeline = IrnMakeRenderPipeline::new(output_format, bind_group_layouts);
        pipeline.label = Some(format!("{label} pipeline"));
        pipeline.input_pins.vertex_shader.connect(vertex_shader);
        pipeline.input_pins.fragment_shader.connect(fragment_shader);
        let pipeline_node = graph.add_node(pipeline);

        let mut render_pass = IrnRenderPass::new(Some(label), bind_groups, vertex_count);
        render_pass.pipeline.connect(pipeline_node);
        // The render size is fed by the same `IrnRenderSizeExpression` that feeds
        // this pass's RENDERSIZE UBO, so the expression is evaluated once.
        render_pass.render_size.connect(render_size_producer);
        let node: IrPinRef = graph.add_node(render_pass).into();

        // A persistent buffer captures this pass's output into its frame history,
        // read back as last frame next frame.
        if let Some(history_id) = pass.TARGET.as_ref().and_then(|target| {
            named_buffers
                .iter()
                .find(|b| b.name == *target)
                .and_then(|b| b.persistent_history_id)
        }) {
            let mut write = IrnFrameHistoryWrite::new(history_id, 1); // ISF feedback is ping-pong: the buffer only ever reads 1 frame ago.
            write.input_pins.image.connect_raw(node);
            graph.add_node(write);
        }

        // Update named buffer sources for subsequent passes.
        // Both persistent and transient buffers point at this pass node here to
        // create a dependency edge ensuring correct execution order.
        // See `31-Persistent Buffer Multipass Ordering.md`
        if let Some(target) = &pass.TARGET {
            named_buffer_sources.insert(target.clone(), node);
        }

        output_node = Some(node);
    }

    let output_node = output_node.ok_or("ISF must have at least one pass")?;

    // An output pass with a custom WIDTH/HEIGHT renders at its own size; the runtime
    // fits the graph output to the requested render_size at the output boundary
    // (see `Runtime::render` and `81-Render Size at the Output Boundary.md`), so
    // no resize node is injected here.
    Ok(output_node)
}

fn transparent_fallback_graph() -> IrNode {
    let mut graph = IrnGraph::default();
    let mut flat_color = IrnFlatColor::default();
    flat_color
        .input_pins
        .color
        .connect_raw(graph.add_node(IrnConstant::new(ColorValue {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.,
        })));
    flat_color
        .input_pins
        .size
        .connect(graph.add_node(IrnRenderSize));
    let output = graph.add_node(flat_color);
    graph.set_output(output);
    graph.into_node()
}

/// A `MakeShader` node compiling WGSL for one stage, its pins fed by constants.
/// (The live-coding path would feed `code` from a `String` variable instead.)
fn make_wgsl_shader_node(
    // TODO this function should move to a helper file, its generic
    graph: &mut IrnGraph,
    wgsl: String, // TODO should be &str ?
    stage: ShaderStage,
) -> OutputPin<dtype::Shader> {
    let code = graph.add_node(IrnConstant::new(StringValue(wgsl)));
    let language = graph.add_node(IrnConstant::new(EnumValue::label_only(
        ShaderLanguage::Wgsl.label(),
    )));
    let stage = graph.add_node(IrnConstant::new(EnumValue::label_only(stage.label()))); // TODO use the auto bridge for enums
    let entry_point = graph.add_node(IrnConstant::new(StringValue("main".to_owned())));
    let mut shader = IrnMakeShader::default();
    shader.input_pins.code.connect(code);
    shader.input_pins.language.connect(language);
    shader.input_pins.stage.connect(stage);
    shader.input_pins.entry_point.connect(entry_point);
    graph.add_node(shader).output_pin()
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
