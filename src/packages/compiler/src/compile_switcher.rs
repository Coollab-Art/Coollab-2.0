use crate::compile_isf::{compile_isf, CompiledIsfInfo};
use crate::compile_layers::{compile_layers, resolve_input_pins, LayerSource};
use crate::error::*;
use runtime_desc::prelude::*;
use std::path::Path;
use utils::{format_base36, stable_hash_two_strings};
use variables::prelude::*;

// TODO(Switcher) code review this

/// Describes a single layer (ISF shader) to compile.
/// This is the compiler's input - the editor builds these from its UI state.
pub struct Layer {
    pub name: String,
    /// Path relative to the nodes base (e.g. "2D/Test ISF/coco_lasers.fs").
    pub node_path: String,
}

/// Describes a scene (one or more layers) to compile.
pub struct Scene {
    pub name: String,
    pub layers: Vec<Layer>,
}

/// Describes the full switcher configuration to compile.
pub struct SwitcherSource {
    pub scenes: Vec<Scene>,
    /// Post-process layers applied on top of the entire switcher output.
    pub post_layers: Vec<Layer>,
    pub active_subgraph_variable_id: VariableId,
    pub reset_time_on_scene_change_variable_id: VariableId,
}

/// Result of compiling the switcher.
pub struct CompiledSwitcher {
    pub graph_desc: RuntimeGraphDesc,
    /// All variables from all scenes and post-layers, for Blackboard registration.
    pub variables: Vec<(VariableId, NamedVariable)>,
}

/// Compile a full switcher configuration into a RuntimeGraphDesc.
pub fn compile_switcher(source: &SwitcherSource, nodes_base: &Path) -> Result<CompiledSwitcher> {
    let mut top_graph = RuntimeGraphDesc::default();
    let mut all_variables = Vec::new();

    // Compile each scene into its own subgraph
    let mut subgraphs = Vec::new();
    let mut variables_per_subgraph = Vec::new();
    for scene in &source.scenes {
        let (graph, variables) = compile_scene(scene, nodes_base)?;
        variables_per_subgraph.push(variables.iter().map(|(id, _)| id.clone()).collect());
        all_variables.extend(variables);
        subgraphs.push(graph);
    }

    let switcher_desc = RtnSwitcherDesc {
        label: Some("Switcher".to_owned()),
        subgraphs,
        active_subgraph_variable_id: source.active_subgraph_variable_id.clone(),
        variables_per_subgraph,
        reset_time_on_scene_change_variable_id: source
            .reset_time_on_scene_change_variable_id
            .clone(),
    };

    let switcher_node_id = top_graph.add_node(RuntimeNodeDesc::Switcher(switcher_desc));

    if source.post_layers.is_empty() {
        top_graph.set_output_node_index(switcher_node_id);
    } else {
        // Compile post-process layers into the same graph, chaining from the switcher output.
        let sources = read_layer_sources(&source.post_layers, nodes_base)?;
        let layer_sources: Vec<LayerSource> = sources
            .iter()
            .map(|(folder, content, name)| LayerSource {
                path_to_folder: folder,
                content,
                name,
            })
            .collect();
        let info = compile_layers(&layer_sources, &mut top_graph)?;
        resolve_input_pins(&mut top_graph, switcher_node_id);
        all_variables.extend(info.variables);
        top_graph.set_output_node_index(info.output_node_index);
    }

    Ok(CompiledSwitcher {
        graph_desc: top_graph,
        variables: all_variables,
    })
}

/// Compile a single scene (one or more layers) into a RuntimeGraphDesc.
fn compile_scene(
    scene: &Scene,
    nodes_base: &Path,
) -> Result<(RuntimeGraphDesc, Vec<(VariableId, NamedVariable)>)> {
    let mut graph = RuntimeGraphDesc::default();

    if scene.layers.len() == 1 {
        let layer = &scene.layers[0];
        let info = compile_layer(layer, nodes_base, &mut graph)?;
        graph.set_output_node_index(info.output_node_index);
        Ok((graph, info.variables))
    } else {
        let sources = read_layer_sources(&scene.layers, nodes_base)?;
        let layer_sources: Vec<LayerSource> = sources
            .iter()
            .map(|(folder, content, name)| LayerSource {
                path_to_folder: folder,
                content,
                name,
            })
            .collect();
        let info = compile_layers(&layer_sources, &mut graph)?;
        graph.set_output_node_index(info.output_node_index);
        Ok((graph, info.variables))
    }
}

/// Compile a single layer, dispatching to ISF or video compilation as appropriate.
fn compile_layer(
    layer: &Layer,
    nodes_base: &Path,
    graph: &mut RuntimeGraphDesc,
) -> Result<CompiledIsfInfo> {
    if let Some(video_path) = layer.node_path.strip_prefix("video:") {
        compile_video(std::path::Path::new(video_path), graph)
    } else {
        let (folder, content) = read_layer_source(layer, nodes_base)?;
        compile_isf(&folder, &content, &layer.name, graph)
    }
}

/// Compile a video player node into the graph.
fn compile_video(video_path: &Path, graph: &mut RuntimeGraphDesc) -> Result<CompiledIsfInfo> {
    let file_name = video_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("video");

    let time_variable_id = VariableId(format!(
        "VideoTime@{}",
        format_base36(stable_hash_two_strings(
            &video_path.to_string_lossy(),
            "TIME",
        ))
    ));

    let variables = vec![(
        time_variable_id.clone(),
        NamedVariable {
            name: "Time".to_owned(),
            variable: Variable::Time(TimeData::ZERO, TimeMetadata::default()),
        },
    )];
    for (id, var) in &variables {
        graph.add_variable(id.clone(), var.clone());
    }

    let video_node = graph.add_node(RuntimeNodeDesc::VideoPlayer(RtnVideoPlayerDesc {
        label: Some(file_name.to_owned()),
        path: video_path.to_path_buf(),
        time_variable_id,
    }));

    // TODO(Switcher) the resize node should be at the end of the render graph, not just after the video node
    // Resize to render size with letterboxing so the video adapts to the output window size.
    let resize_node = graph.add_node(RuntimeNodeDesc::ResizeToRenderSize(
        RtnResizeToRenderSizeDesc {
            label: Some(format!("Resize '{file_name}'")),
            input_node: video_node,
            behaviour: ResizeBehaviour {
                placement: ResizePlacement::Fit,
                filter: ResizeFilter::Linear,
            },
        },
    ));

    Ok(CompiledIsfInfo {
        output_node_index: resize_node,
        variables,
        input_pins: Vec::new(),
    })
}

/// Read an ISF layer's content from disk.
fn read_layer_source(layer: &Layer, nodes_base: &Path) -> Result<(std::path::PathBuf, String)> {
    let file_path = nodes_base.join(&layer.node_path);
    let content = std::fs::read_to_string(&file_path)
        .map_err(|error| format!("Failed to read '{}': {error}", file_path.display()))?;
    let folder = file_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| nodes_base.to_path_buf());
    Ok((folder, content))
}

/// Read multiple layer sources from disk.
fn read_layer_sources(
    layers: &[Layer],
    nodes_base: &Path,
) -> Result<Vec<(std::path::PathBuf, String, String)>> {
    layers
        .iter()
        .map(|layer| {
            let (folder, content) = read_layer_source(layer, nodes_base)?;
            Ok((folder, content, layer.name.clone()))
        })
        .collect()
}
