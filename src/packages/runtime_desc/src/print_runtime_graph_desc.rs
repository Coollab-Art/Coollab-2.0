use crate::prelude::*;
use std::fmt::Write;
use values::prelude::Value;

/// Pretty-print a `RuntimeGraphDesc` to stdout for debugging the compiler's
/// output. The body currently writes into a string buffer that's never flushed
/// — uncomment the trailing `println!` to actually see output.
pub fn print_runtime_graph_desc(desc: &RuntimeGraphDesc) {
    let mut out = String::new();
    writeln!(
        out,
        "=== RuntimeGraph ({} nodes, {} resources) ===",
        desc.nodes.len(),
        desc.resources.len()
    )
    .unwrap();
    writeln!(out).unwrap();

    // Resources
    if !desc.resources.is_empty() {
        writeln!(out, "--- Resources ---").unwrap();
        for (i, resource) in desc.resources.iter().enumerate() {
            let label_str = match resource.label() {
                Some(label) => format!(" \"{label}\""),
                None => String::new(),
            };
            match resource {
                ResourceDesc::PingPongTexture(pp) => {
                    writeln!(
                        out,
                        "  [R{i}{label_str}] PingPongTexture (format: {:?})",
                        pp.format
                    )
                    .unwrap();
                }
            }
        }
        writeln!(out).unwrap();
    }

    // Nodes
    writeln!(out, "--- Nodes ---").unwrap();
    for (i, node_desc) in desc.nodes.iter().enumerate() {
        let is_output = desc.output_node_index == Some(RuntimeNodeIndex(i));
        let output_marker = if is_output { " [OUTPUT]" } else { "" };
        let label_str = match node_desc.label() {
            Some(label) => format!(" \"{label}\""),
            None => String::new(),
        };

        match node_desc {
            RuntimeNodeDesc::GraphInput { slot } => {
                writeln!(
                    out,
                    "  [N{i}{label_str}] GraphInput(slot={slot}){output_marker}"
                )
                .unwrap();
            }
            RuntimeNodeDesc::LoadImage(img) => {
                let filename = match &img.path {
                    DataSource::Constant(Value::Path(path)) => utils::display_filename(path.raw()),
                    DataSource::Variable(id) => format!("variable {id}"),
                    other => format!("{other:?}"),
                };
                writeln!(
                    out,
                    "  [N{i}{label_str}] LoadImage(\"{filename}\"){output_marker}"
                )
                .unwrap();
            }
            RuntimeNodeDesc::UniformBuffer(ubo) => {
                writeln!(
                    out,
                    "  [N{i}{label_str}] UniformBuffer (size: {} bytes){output_marker}",
                    ubo.size
                )
                .unwrap();
                for (j, uniform) in ubo.uniforms.iter().enumerate() {
                    let source = format_uniform_source(&uniform.source);
                    writeln!(out, "    [{j}] offset={}, source={source}", uniform.offset).unwrap();
                }
            }
            RuntimeNodeDesc::RenderPass(shader) => {
                writeln!(out, "  [N{i}{label_str}] RenderPass{output_marker}").unwrap();
                writeln!(
                    out,
                    "    output_target: {}",
                    format_output_target(&shader.output_target, &desc.resources)
                )
                .unwrap();
                writeln!(out, "    output_format: {:?}", shader.output_format).unwrap();
                {
                    let w = shader
                        .output_size
                        .width
                        .as_deref()
                        .unwrap_or("render_size.width");
                    let h = shader
                        .output_size
                        .height
                        .as_deref()
                        .unwrap_or("render_size.height");
                    writeln!(out, "    output_size: {w}, {h}").unwrap();
                }
                writeln!(
                    out,
                    "    bind_group_layouts: {:?}",
                    shader.pipeline.bind_group_layouts
                )
                .unwrap();

                writeln!(out, "    bind_groups:").unwrap();
                for (j, bg) in shader.bind_groups.iter().enumerate() {
                    writeln!(out, "      [group {j}]").unwrap();
                    for (k, entry) in bg.entries.iter().enumerate() {
                        writeln!(
                            out,
                            "        [{k}] {}",
                            format_bind_group_entry(entry, &desc.nodes, &desc.resources)
                        )
                        .unwrap();
                    }
                }
            }
            RuntimeNodeDesc::ResizeImage(resize_desc) => {
                let target = match resize_desc.target_size {
                    ResizeTarget::Fixed(size) => format!("{}x{}", size.width, size.height),
                    ResizeTarget::RenderSize => "render_size".to_owned(),
                };
                writeln!(
                    out,
                    "  [N{i}{label_str}] ResizeImage(input={}, target_size={target}, placement={:?}, filter={:?}){output_marker}",
                    format_node_ref(resize_desc.input_node, &desc.nodes),
                    resize_desc.behaviour.placement,
                    resize_desc.behaviour.filter,
                )
                .unwrap();
            }
            RuntimeNodeDesc::Switcher(switcher_desc) => {
                writeln!(
                    out,
                    "  [N{i}{label_str}] Switcher({} subgraphs){output_marker}",
                    switcher_desc.subgraphs.len()
                )
                .unwrap();
            }
            RuntimeNodeDesc::Subgraph(subgraph_desc) => {
                writeln!(
                    out,
                    "  [N{i}{label_str}] Subgraph({} nodes, {} pins){output_marker}",
                    subgraph_desc.graph.nodes.len(),
                    subgraph_desc.graph.input_pins.len(),
                )
                .unwrap();
                for (pin_index, source) in subgraph_desc.input_pin_sources.iter().enumerate() {
                    let pin_label = subgraph_desc
                        .graph
                        .input_pins
                        .get(pin_index)
                        .map(|p| p.label.as_str())
                        .unwrap_or("?");
                    let source_str = match source {
                        Some(idx) => format_node_ref(*idx, &desc.nodes),
                        None => "<unresolved>".to_owned(),
                    };
                    writeln!(out, "    pin[{pin_index} \"{pin_label}\"] <- {source_str}").unwrap();
                }
            }
            RuntimeNodeDesc::AudioInput(audio_desc) => {
                writeln!(
                    out,
                    "  [N{i}{label_str}] AudioInput(duration={:?}, out={:?}){output_marker}",
                    audio_desc.input_duration, audio_desc.output_sample_count
                )
                .unwrap();
            }
            RuntimeNodeDesc::FFT(fft_desc) => {
                writeln!(
                    out,
                    "  [N{i}{label_str}] FFT(input={}){output_marker}",
                    format_node_ref(fft_desc.input_node, &desc.nodes)
                )
                .unwrap();
            }
            RuntimeNodeDesc::AudioVolume(volume_desc) => {
                writeln!(
                    out,
                    "  [N{i}{label_str}] AudioVolume(input={}){output_marker}",
                    format_node_ref(volume_desc.input_node, &desc.nodes)
                )
                .unwrap();
            }
            RuntimeNodeDesc::PerChannel(per_ch_desc) => {
                writeln!(
                    out,
                    "  [N{i}{label_str}] PerChannel(input={}, inner={:?}){output_marker}",
                    format_node_ref(per_ch_desc.input_node, &desc.nodes),
                    per_ch_desc.inner_node.label().unwrap_or("?")
                )
                .unwrap();
            }
            RuntimeNodeDesc::VideoPlayer(video_desc) => {
                let filename = utils::display_filename(&video_desc.path);
                writeln!(
                    out,
                    "  [N{i}{label_str}] VideoPlayer(\"{filename}\"){output_marker}"
                )
                .unwrap();
            }
        }
        writeln!(out).unwrap();
    }

    // println!("{out}");
}

fn format_uniform_source(source: &UniformSourceDesc) -> String {
    match source {
        UniformSourceDesc::BlackboardVariable { id, field } => {
            let field_str = match field {
                Some(VariableField::Time(TimeField::Time)) => ".time",
                Some(VariableField::Time(TimeField::DeltaTime)) => ".delta_time",
                None => "",
            };
            format!("Blackboard(\"{id}\"{field_str})")
        }
        UniformSourceDesc::RenderSize(isf) => {
            let w = isf.width.as_deref().unwrap_or("render_size.width");
            let h = isf.height.as_deref().unwrap_or("render_size.height");
            format!("RenderSize({w}, {h})")
        }
    }
}

fn format_node_ref(index: RuntimeNodeIndex, nodes: &[RuntimeNodeDesc]) -> String {
    let label_str = nodes
        .get(index.0)
        .and_then(|n| n.label())
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default();
    format!("N{}{label_str}", index.0)
}

fn format_resource_ref(index: ResourceIndex, resources: &[ResourceDesc]) -> String {
    let label_str = resources
        .get(index.0)
        .and_then(|r| r.label())
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default();
    format!("R{}{label_str}", index.0)
}

fn format_bind_group_entry(
    entry: &BindGroupEntryDesc,
    nodes: &[RuntimeNodeDesc],
    resources: &[ResourceDesc],
) -> String {
    match entry {
        BindGroupEntryDesc::UniformBuffer(source) => {
            format!(
                "UniformBuffer({})",
                format_data_source(source, nodes, resources)
            )
        }
        BindGroupEntryDesc::Texture2d(desc) => {
            format!(
                "Texture2d({})",
                format_data_source(&desc.source, nodes, resources)
            )
        }
    }
}

fn format_data_source(
    source: &DataSource,
    nodes: &[RuntimeNodeDesc],
    resources: &[ResourceDesc],
) -> String {
    match source {
        DataSource::NodeOutput(index) => format!("node={}", format_node_ref(*index, nodes)),
        DataSource::PingPongRead { resource_index } => {
            format!(
                "PingPongRead={}",
                format_resource_ref(*resource_index, resources)
            )
        }
        DataSource::FlatColor { r, g, b, a } => format!("FlatColor({r}, {g}, {b}, {a})"),
        DataSource::InputPin { pin_index } => format!("InputPin({pin_index})"),
        DataSource::Constant(value) => format!("Constant({value:?})"),
        DataSource::Variable(id) => format!("Variable(\"{id}\")"),
    }
}

fn format_output_target(target: &OutputTargetDesc, resources: &[ResourceDesc]) -> String {
    match target {
        OutputTargetDesc::TransientTexture => "TransientTexture".to_string(),
        OutputTargetDesc::PingPongWrite { resource_index } => {
            format!(
                "PingPongWrite({})",
                format_resource_ref(*resource_index, resources)
            )
        }
    }
}
