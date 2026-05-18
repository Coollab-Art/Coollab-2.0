use crate::compile_isf::compile_isf;
use crate::compiled_module::{CompiledModule, ModuleSignature};
use crate::error::*;
use crate::link::{finalize_for_runtime, link_chain, link_modifier_chain_onto};
use runtime_desc::prelude::*;
use std::path::Path;
use utils::{format_base36, stable_hash_two_strings};
use variables::prelude::*;

// TODO(Switcher) code review this

/// One layer in a switcher scene or post-process stack: either an ISF
/// shader (by file path) or a video (by `video:<path>` prefix).
pub struct Layer {
    /// Human-readable label for logs / errors.
    pub name: String,
    /// Path relative to the nodes base (e.g. `"2D/Test ISF/coco_lasers.fs"`),
    /// or `"video:<path>"` for a video layer.
    pub node_path: String,
}

/// A scene: an ordered stack of layers compiled and chained together.
/// Layer 0 must be a Generator; subsequent layers must be Modifiers.
pub struct Scene {
    /// Human-readable scene name, used in error messages.
    pub name: String,
    /// Ordered layer stack (bottom-up).
    pub layers: Vec<Layer>,
}

/// The full switcher configuration: scenes (the user switches between
/// them at runtime via `active_subgraph_variable_id`) plus optional
/// post-process layers applied on top of the active scene's output.
pub struct SwitcherSource {
    /// One graph per scene; the active one renders each frame.
    pub scenes: Vec<Scene>,
    /// Post-process layers applied on top of the entire switcher output.
    pub post_layers: Vec<Layer>,
    /// Blackboard variable selecting which scene is currently active.
    pub active_subgraph_variable_id: VariableId,
    /// Blackboard variable controlling whether Time/FrameIndex reset on scene change.
    pub reset_time_on_scene_change_variable_id: VariableId,
}

/// Result of compiling the switcher.
pub struct CompiledSwitcher {
    /// The fully compiled top-level graph, ready to hand to `Runtime::new`.
    pub graph_desc: RuntimeGraphDesc,
    /// All variables from all scenes and post-layers, for Blackboard registration.
    pub variables: Vec<(VariableId, NamedVariable)>,
}

/// Compile a full switcher configuration into a `RuntimeGraphDesc`.
pub fn compile_switcher(source: &SwitcherSource, nodes_base: &Path) -> Result<CompiledSwitcher> {
    let mut top_graph = RuntimeGraphDesc::default();
    let mut all_variables = Vec::new();

    // Compile each scene into its own subgraph.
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
        // The first post-layer is conventionally a Modifier consuming the
        // switcher's output (which contradicts link_chain's "leading
        // Generator" rule), so use link_modifier_chain_onto instead. It
        // drains each post-module's Blackboard variables into
        // top_graph.variables, which we pick up below.
        let post_modules = compile_layers(&source.post_layers, nodes_base)?;
        let final_output =
            link_modifier_chain_onto(&mut top_graph, switcher_node_id, post_modules)?;
        top_graph.set_output_node_index(final_output);
    }
    all_variables.extend(top_graph.variables.iter().cloned());

    Ok(CompiledSwitcher {
        graph_desc: top_graph,
        variables: all_variables,
    })
}

/// Compile a single scene (one or more layers) into a `RuntimeGraphDesc`
/// ready to be plugged into `RtnSwitcherDesc::subgraphs`. Layer 0 must be
/// a Generator; subsequent layers must be Modifiers (per `link_chain`'s
/// contract).
fn compile_scene(
    scene: &Scene,
    nodes_base: &Path,
) -> Result<(RuntimeGraphDesc, Vec<(VariableId, NamedVariable)>)> {
    let modules = compile_layers(&scene.layers, nodes_base)?;
    let linked = link_chain(modules).map_err(|error| format!("Scene '{}': {error}", scene.name))?;
    let variables = linked.graph.variables.clone();
    let graph = finalize_for_runtime(linked);
    Ok((graph, variables))
}

fn compile_layers(layers: &[Layer], nodes_base: &Path) -> Result<Vec<CompiledModule>> {
    layers
        .iter()
        .map(|layer| compile_layer(layer, nodes_base))
        .collect()
}

/// Compile a single layer (ISF shader, or `video:...` placeholder for a video layer).
fn compile_layer(layer: &Layer, nodes_base: &Path) -> Result<CompiledModule> {
    if let Some(video_path) = layer.node_path.strip_prefix("video:") {
        compile_video(std::path::Path::new(video_path))
    } else {
        let (folder, content) = read_layer_source(layer, nodes_base)?;
        compile_isf(&folder, &content, &layer.name)
    }
}

/// Compile a video player as a Generator (produces an image, no input pins).
fn compile_video(video_path: &Path) -> Result<CompiledModule> {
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

    let mut graph = RuntimeGraphDesc::default();
    graph.add_variable(
        time_variable_id.clone(),
        NamedVariable {
            name: "Time".to_owned(),
            variable: Variable::Time(TimeData::ZERO, TimeMetadata::default()),
        },
    );

    let video_node = graph.add_node(RuntimeNodeDesc::VideoPlayer(RtnVideoPlayerDesc {
        label: Some(file_name.to_owned()),
        path: video_path.to_path_buf(),
        time_variable_id,
    }));

    // TODO(Switcher) the resize node should be at the end of the render graph, not just after the video node.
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
    graph.set_output_node_index(resize_node);

    Ok(CompiledModule {
        graph,
        signature: ModuleSignature::Generator,
        auxiliary_image_pin_indices: Vec::new(),
        label: file_name.to_owned(),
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
