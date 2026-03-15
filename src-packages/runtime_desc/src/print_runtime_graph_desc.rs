use crate::prelude::*;
use crate::wgpu;
use crate::wgpu::naga;
use std::collections::HashMap;
use std::fmt::Write;

pub fn print_runtime_graph_desc(desc: &RuntimeGraphDesc, output_node_id: &RuntimeNodeId) {
    let short_ids = build_short_id_map(desc);
    let node_labels: HashMap<RuntimeNodeId, Option<&str>> = desc
        .nodes
        .iter()
        .map(|(id, node_desc)| (id.clone(), node_desc.label()))
        .collect();
    let resource_labels: HashMap<ResourceId, Option<&str>> = desc
        .resources
        .iter()
        .map(|(id, resource_desc)| (id.clone(), resource_desc.label()))
        .collect();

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
        for (id, resource) in &desc.resources {
            let short = &short_ids[&IdKey::Resource(id.clone())];
            let label_str = match resource.label() {
                Some(label) => format!(" \"{label}\""),
                None => String::new(),
            };
            match resource {
                ResourceDesc::PingPongTexture(pp) => {
                    writeln!(
                        out,
                        "  [{short}{label_str}] PingPongTexture (format: {:?})",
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
    for (id, node_desc) in &desc.nodes {
        let short = &short_ids[&IdKey::Node(id.clone())];
        let is_output = id == output_node_id;
        let output_marker = if is_output { " [OUTPUT]" } else { "" };
        let label_str = match node_desc.label() {
            Some(label) => format!(" \"{label}\""),
            None => String::new(),
        };

        match node_desc {
            RuntimeNodeDesc::LoadImage(img) => {
                let filename = img
                    .path
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_else(|| img.path.display().to_string());
                writeln!(
                    out,
                    "  [{short}{label_str}] LoadImage(\"{filename}\"){output_marker}"
                )
                .unwrap();
            }
            RuntimeNodeDesc::UniformBuffer(ubo) => {
                writeln!(
                    out,
                    "  [{short}{label_str}] UniformBuffer (size: {} bytes){output_marker}",
                    ubo.size
                )
                .unwrap();
                for (i, uniform) in ubo.uniforms.iter().enumerate() {
                    let source = format_uniform_source(&uniform.source, &short_ids);
                    writeln!(out, "    [{i}] offset={}, source={source}", uniform.offset).unwrap();
                }
            }
            RuntimeNodeDesc::RenderPass(shader) => {
                writeln!(out, "  [{short}{label_str}] RenderPass{output_marker}").unwrap();
                writeln!(
                    out,
                    "    output_target: {}",
                    format_output_target(&shader.output_target, &short_ids, &resource_labels)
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
                for (i, bg) in shader.bind_groups.iter().enumerate() {
                    writeln!(out, "      [group {i}]").unwrap();
                    for (j, entry) in bg.entries.iter().enumerate() {
                        writeln!(
                            out,
                            "        [{j}] {}",
                            format_bind_group_entry(
                                entry,
                                &short_ids,
                                &node_labels,
                                &resource_labels
                            )
                        )
                        .unwrap();
                    }
                }

                // Convert naga module to WGSL
                // TODO option to choose if we show WGSL or not (would also be nice to have the original glsl code)
                // let wgsl = naga_to_wgsl(&shader.pipeline.fragment_source);
                // writeln!(out, "    --- WGSL ---").unwrap();
                // for line in wgsl.lines() {
                //     writeln!(out, "    | {line}").unwrap();
                // }
                // writeln!(out, "    --- end WGSL ---").unwrap();
            }
            RuntimeNodeDesc::ResizeToRenderSize(desc) => {
                writeln!(
                    out,
                    "  [{short}{label_str}] ResizeToRenderSize(input={}, placement={:?}, filter={:?}){output_marker}",
                    format_node_ref(&desc.input_node, &short_ids, &node_labels),
                    desc.behaviour.placement,
                    desc.behaviour.filter,
                )
                .unwrap();
            }
        }
        writeln!(out).unwrap();
    }

    // println!("{out}");
}

fn naga_to_wgsl(source: &wgpu::ShaderSource<'static>) -> String {
    match source {
        wgpu::ShaderSource::Naga(module) => {
            let module: &naga::Module = module.as_ref();
            let info = match naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(module)
            {
                Ok(info) => info,
                Err(e) => return format!("<validation error: {e}>"),
            };

            let mut wgsl = String::new();
            match naga::back::wgsl::Writer::new(&mut wgsl, naga::back::wgsl::WriterFlags::empty())
                .write(module, &info)
            {
                Ok(()) => wgsl,
                Err(e) => format!("<wgsl write error: {e}>"),
            }
        }
        wgpu::ShaderSource::Wgsl(code) => code.to_string(),
        _ => "<unsupported shader source>".to_string(),
    }
}

// Short ID helpers

#[derive(Clone, PartialEq, Eq, Hash)]
enum IdKey {
    Node(RuntimeNodeId),
    Resource(ResourceId),
}

fn build_short_id_map(desc: &RuntimeGraphDesc) -> HashMap<IdKey, String> {
    let mut map = HashMap::new();
    for (i, (id, _)) in desc.nodes.iter().enumerate() {
        map.insert(IdKey::Node(id.clone()), format!("N{i}"));
    }
    for (i, (id, _)) in desc.resources.iter().enumerate() {
        map.insert(IdKey::Resource(id.clone()), format!("R{i}"));
    }
    map
}

fn format_uniform_source(
    source: &UniformSourceDesc,
    _short_ids: &HashMap<IdKey, String>,
) -> String {
    match source {
        UniformSourceDesc::BlackboardVariable { id } => format!("Blackboard(\"{id}\")"),
        UniformSourceDesc::RuntimeInternalVariable { id } => format!("Internal(\"{id}\")"),
        UniformSourceDesc::RuntimeNode { id } => format!("Node({:?})", id), // TODO use short id if we add nodes as uniform sources
        UniformSourceDesc::RenderSize(isf) => {
            let w = isf.width.as_deref().unwrap_or("render_size.width");
            let h = isf.height.as_deref().unwrap_or("render_size.height");
            format!("RenderSize({w}, {h})")
        }
    }
}

fn format_node_ref(
    node_id: &RuntimeNodeId,
    short_ids: &HashMap<IdKey, String>,
    node_labels: &HashMap<RuntimeNodeId, Option<&str>>,
) -> String {
    let short = short_ids
        .get(&IdKey::Node(node_id.clone()))
        .map(|s| s.as_str())
        .unwrap_or("???");
    let label_str = node_labels
        .get(node_id)
        .and_then(|l| *l)
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default();
    format!("{short}{label_str}")
}

fn format_resource_ref(
    resource_id: &ResourceId,
    short_ids: &HashMap<IdKey, String>,
    resource_labels: &HashMap<ResourceId, Option<&str>>,
) -> String {
    let short = short_ids
        .get(&IdKey::Resource(resource_id.clone()))
        .map(|s| s.as_str())
        .unwrap_or("???");
    let label_str = resource_labels
        .get(resource_id)
        .and_then(|l| *l)
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default();
    format!("{short}{label_str}")
}

fn format_bind_group_entry(
    entry: &BindGroupEntryDesc,
    short_ids: &HashMap<IdKey, String>,
    node_labels: &HashMap<RuntimeNodeId, Option<&str>>,
    resource_labels: &HashMap<ResourceId, Option<&str>>,
) -> String {
    match entry {
        BindGroupEntryDesc::UniformBuffer { node_id } => {
            format!(
                "UniformBuffer(node={})",
                format_node_ref(node_id, short_ids, node_labels)
            )
        }
        BindGroupEntryDesc::Texture2d(desc) => match &desc.source {
            Texture2dSourceDesc::RuntimeNode { id } => {
                format!(
                    "Texture2d(node={})",
                    format_node_ref(id, short_ids, node_labels)
                )
            }
            Texture2dSourceDesc::PingPongRead { resource_id } => {
                format!(
                    "Texture2d(PingPongRead={})",
                    format_resource_ref(resource_id, short_ids, resource_labels)
                )
            }
            Texture2dSourceDesc::FlatColor { r, g, b, a } => {
                format!("Texture2d(FlatColor({r}, {g}, {b}, {a}))")
            }
        },
    }
}

fn format_output_target(
    target: &OutputTargetDesc,
    short_ids: &HashMap<IdKey, String>,
    resource_labels: &HashMap<ResourceId, Option<&str>>,
) -> String {
    match target {
        OutputTargetDesc::TransientTexture => "TransientTexture".to_string(),
        OutputTargetDesc::PingPongWrite { resource_id } => {
            format!(
                "PingPongWrite({})",
                format_resource_ref(resource_id, short_ids, resource_labels)
            )
        }
    }
}
