//! DISABLED (not compiled - its `mod` declaration in `lib.rs` is commented out)
//! pending the full layer/linker redesign, together with `link.rs`. It predates
//! the IR design; its only consumer (`editor-dioxus`) is excluded from the
//! workspace. It targets APIs from before the composite-node model, so re-enabling it means updating it.

use crate::isf;
use crate::link::{link_chain, link_modifier_chain_onto};
use compiler_backend::ir::*;
use runtime::operations::prelude::{DtyTime, TimeComponent, TimeUnit};
use std::path::Path;
use utils::Result;
use values::prelude::*;
use variables::prelude::*;

// TODO(Switcher) code review this

/// One layer in a switcher scene or post-process stack: either an ISF
/// shader (by file path) or a video (by `video:<path>` prefix).
pub struct Layer {
    pub name: String,
    /// Path relative to the nodes base (e.g. `"2D/Test ISF/coco_lasers.fs"`),
    /// or `"video:<path>"` for a video layer.
    pub node_path: String,
}

/// A scene: an ordered stack of layers compiled and chained together.
/// Layer 0 must be a Generator; subsequent layers must be Modifiers.
pub struct Scene {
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

pub struct CompiledSwitcher {
    /// The fully compiled top-level graph (the `IrGraph` IR), ready to codegen
    /// and hand to `Runtime::set_rt_function`.
    pub graph: IrGraph,
    /// All variables from all scenes and post-layers, for Blackboard registration.
    pub variables: Vec<(VariableId, NamedVariable)>,
}

pub fn compile_switcher(source: &SwitcherSource, nodes_base: &Path) -> Result<CompiledSwitcher> {
    let mut top_graph = IrGraph::new();
    let mut all_variables = Vec::new();

    // Compile each scene into its own subgraph.
    let mut subgraphs = Vec::new();
    let mut variables_per_subgraph = Vec::new();
    for scene in &source.scenes {
        let (scene_node, variables) = compile_scene(scene, nodes_base)?;
        variables_per_subgraph.push(variables.iter().map(|(id, _)| id.clone()).collect());
        all_variables.extend(variables);
        subgraphs.push(scene_node);
    }

    let switcher = DtnSwitcher {
        label: Some("Switcher".to_owned()),
        subgraphs,
        active_subgraph_variable_id: source.active_subgraph_variable_id.clone(),
        variables_per_subgraph,
        reset_time_on_scene_change_variable_id: source
            .reset_time_on_scene_change_variable_id
            .clone(),
    };

    let switcher = top_graph.add_node(switcher);

    if source.post_layers.is_empty() {
        top_graph.set_output(switcher);
    } else {
        // The first post-layer is conventionally a Modifier consuming the
        // switcher's output (which contradicts link_chain's "leading
        // Generator" rule), so use link_modifier_chain_onto instead. The
        // post-modules register their Blackboard variables into `post_ctx`,
        // which we fold into `all_variables` below.
        let mut post_ctx = IrConstructionCtx::default();
        let post_modules = compile_layers(&source.post_layers, nodes_base, &mut post_ctx)?;
        let final_output =
            link_modifier_chain_onto(&mut top_graph, switcher, post_modules, &mut post_ctx)?;
        top_graph.set_output(final_output);
        all_variables.extend(post_ctx.variables().iter().cloned());
    }

    Ok(CompiledSwitcher {
        graph: top_graph,
        variables: all_variables,
    })
}

/// Layer 0 must be a Generator; subsequent layers must be Modifiers (per
/// `link_chain`'s contract). Returns the scene as a single (not-yet-generated)
/// `IrNode` for embedding as an `DtnSwitcher` subgraph, plus its Blackboard
/// variables.
fn compile_scene(
    scene: &Scene,
    nodes_base: &Path,
) -> Result<(IrNode, Vec<(VariableId, NamedVariable)>)> {
    // A per-scene ctx isolates this scene's variables so the Switcher can record
    // them in `variables_per_subgraph` (for per-scene Time/FrameIndex reset).
    let mut ctx = IrConstructionCtx::default();
    let layers = compile_layers(&scene.layers, nodes_base, &mut ctx)?;
    let scene_node =
        link_chain(layers, &mut ctx).map_err(|error| format!("Scene '{}': {error}", scene.name))?;
    let variables = ctx.variables().to_vec();
    Ok((scene_node, variables))
}

fn compile_layers(
    layers: &[Layer],
    nodes_base: &Path,
    ctx: &mut IrConstructionCtx,
) -> Result<Vec<IrNode>> {
    layers
        .iter()
        .map(|layer| compile_layer(layer, nodes_base, ctx))
        .collect()
}

fn compile_layer(layer: &Layer, nodes_base: &Path, ctx: &mut IrConstructionCtx) -> Result<IrNode> {
    if let Some(video_path) = layer.node_path.strip_prefix("video:") {
        compile_video(std::path::Path::new(video_path), ctx)
    } else {
        let (folder, content) = read_layer_source(layer, nodes_base)?;
        isf::compile(&folder, &content, &layer.name, ctx)
    }
}

fn compile_video(video_path: &Path, ctx: &mut IrConstructionCtx) -> Result<IrNode> {
    let file_name = video_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("video");

    let time_variable_id = VariableId::stable("VideoTime", &video_path.to_string_lossy(), "TIME");

    let mut graph = IrGraph::new();
    ctx.register_variable(
        time_variable_id.clone(),
        NamedVariable {
            name: "Time".to_owned(),
            value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
        },
    );

    // The video reads its playback time through a pin, fed by the Time variable
    // registered above (so a Switcher can still reset that variable), converted
    // to float seconds.
    let time = graph.add_node(DtnVariable::<DtyTime>::new(time_variable_id));
    let mut convert = DtnConvertTimeToFloat::new(TimeComponent::Time, TimeUnit::Seconds);
    convert.input_pins.time.connect(time);
    let time_source = graph.add_node(convert);

    // The video node produces frames at the video's native resolution. The runtime
    // fits the graph output to the requested render_size at the output boundary
    // (see `Runtime::render` and `81-Render Size at the Output Boundary.md`), so
    // no resize node is needed here.
    let video = {
        let mut video = DtnVideoPlayer::new(video_path.to_path_buf());
        video.label = Some(file_name.to_owned());
        video.input_pins.time.connect(time_source);
        graph.add_node(video)
    };
    graph.set_output(video);
    graph.label = Some(file_name.to_owned());

    Ok(graph.into_node())
}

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
