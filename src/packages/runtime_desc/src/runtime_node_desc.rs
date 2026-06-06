use crate::prelude::*;
use std::time::Duration;
use utils::ImageSize;
use variables::prelude::VariableId;

/// A single uniform buffer shared between one or more render passes. The
/// runtime materializes this into a `wgpu::Buffer` of `size` bytes and refills
/// the entries each frame from `uniforms`. See `6-Uniform Buffer
/// as RuntimeNode.md`.
#[derive(Debug, Clone)]
pub struct RtnUniformBufferDesc {
    pub label: Option<String>,
    pub size: u32,
    pub uniforms: Vec<UniformDesc>,
}

/// One value packed into the uniform buffer at byte `offset`, sourced from
/// either a Blackboard variable, another node's output, or render size.
#[derive(Debug, Clone)]
pub struct UniformDesc {
    /// Offset inside the buffer to send to the GPU
    pub offset: u32,
    pub source: UniformSourceDesc,
}

/// Selects a specific field from a compound variable type for GPU uniform reads.
/// When `None` is used in `BlackboardVariable::field`, the whole variable data is written.
/// See `65-Time and FrameIndex Variable Types.md`.
#[derive(Debug, Clone)]
pub enum VariableField {
    Time(TimeField),
    // Date(DateField), // future: extract year, month, etc.
}

/// Which scalar to extract from a `TimeData` variable.
#[derive(Debug, Clone)]
pub enum TimeField {
    Time,
    DeltaTime,
}

/// Where a uniform's value comes from each frame.
#[derive(Debug, Clone)]
pub enum UniformSourceDesc {
    BlackboardVariable {
        id: VariableId,
        field: Option<VariableField>,
    },
    RuntimeNode {
        index: RuntimeNodeIndex,
    },
    RenderSize(RenderSizeDesc),
}

/// Resizes its input image to an explicit `target_size`, using the given
/// placement and filter. Fitting the *graph output* to the requested render
/// size is done by the runtime at the output boundary (see `Runtime::render`),
/// so this node is for deliberate, in-graph resizing to a chosen resolution.
/// See `81-Render Size at the Output Boundary.md`.
#[derive(Debug, Clone)]
pub struct RtnResizeImageDesc {
    pub label: Option<String>,
    pub input_node: RuntimeNodeIndex,
    pub target_size: ImageSize,
    pub behaviour: ResizeBehaviour,
}

/// See `54-Switcher Node.md`
#[derive(Debug, Clone)]
pub struct RtnSwitcherDesc {
    pub label: Option<String>,
    pub subgraphs: Vec<RuntimeGraphDesc>,
    pub active_subgraph_variable_id: VariableId,
    /// Variable IDs per subgraph, used to reset Time/FrameIndex on scene change.
    pub variables_per_subgraph: Vec<Vec<VariableId>>,
    /// Bool variable controlling whether Time/FrameIndex reset on scene change.
    pub reset_time_on_scene_change_variable_id: VariableId,
}

/// A linker-instantiated subgraph: wraps one `CompiledModule`'s graph as a
/// node in a parent graph, with explicit wiring from parent nodes to the
/// subgraph's input pins. Distinct from `RtnSwitcherDesc` (which selects
/// among multiple subgraphs based on a variable); a Subgraph node runs its
/// one and only subgraph every frame.
/// See `71-Compiled Module and Linker.md`.
#[derive(Debug, Clone)]
pub struct RtnSubgraphDesc {
    /// Human-readable label for debugging and GPU resource naming.
    pub label: Option<String>,
    /// The module's compiled graph, exactly as the compiler produced it.
    pub graph: RuntimeGraphDesc,
    /// For each pin in `graph.input_pins`, which parent-graph node (if any)
    /// feeds it. `Some(idx)` means "wire this pin to that parent node's
    /// output"; `None` means "still unresolved" -- those get rewritten to a
    /// magenta debug fallback by the linker's `finalize_for_runtime`.
    pub input_pin_sources: Vec<Option<RuntimeNodeIndex>>,
}

/// One node in a `RuntimeGraphDesc`. Each variant maps to a concrete
/// `Rtn*` runtime node that the runtime materializes. New node kinds get
/// added here and as a new `Rtn*` impl in the runtime.
#[derive(Debug, Clone)]
pub enum RuntimeNodeDesc {
    // Boxed because RtnRenderPassDesc is much larger than the other variants
    RenderPass(Box<RtnRenderPassDesc>),
    LoadImage(RtnLoadImageDesc),
    UniformBuffer(RtnUniformBufferDesc),
    ResizeImage(RtnResizeImageDesc),
    Switcher(RtnSwitcherDesc),
    // Boxed because Subgraph wraps a full RuntimeGraphDesc, much larger than the other variants
    Subgraph(Box<RtnSubgraphDesc>),
    AudioInput(RtnAudioInputDesc),
    FFT(RtnFFTDesc),
    Volume(RtnVolumeDesc),
    PerChannel(RtnPerChannelDesc),
    VideoPlayer(RtnVideoPlayerDesc),
}

/// A single fullscreen render pass: shader pipeline + bind groups + output
/// target. The vast majority of ISF/layer nodes compile down to this.
#[derive(Debug, Clone)]
pub struct RtnRenderPassDesc {
    pub label: Option<String>,
    pub pipeline: RenderPipelineDesc,
    pub bind_groups: Vec<BindGroupDesc>,
    pub output_target: OutputTargetDesc,
    pub output_format: wgpu::TextureFormat,
    pub output_size: RenderSizeDesc,
}

impl RuntimeNodeDesc {
    pub fn label(&self) -> Option<&str> {
        match self {
            RuntimeNodeDesc::RenderPass(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::LoadImage(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::UniformBuffer(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::ResizeImage(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::Switcher(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::Subgraph(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::AudioInput(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::FFT(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::Volume(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::PerChannel(desc) => desc.inner_node.label(),
            RuntimeNodeDesc::VideoPlayer(desc) => desc.label.as_deref(),
        }
    }

    /// Returns the subgraphs contained in this node, if any.
    /// Used for recursive walks over the full graph tree (e.g. finding all audio nodes).
    pub fn subgraphs(&self) -> &[RuntimeGraphDesc] {
        match self {
            RuntimeNodeDesc::Switcher(desc) => &desc.subgraphs,
            RuntimeNodeDesc::Subgraph(desc) => std::slice::from_ref(&desc.graph),
            RuntimeNodeDesc::RenderPass(_)
            | RuntimeNodeDesc::LoadImage(_)
            | RuntimeNodeDesc::UniformBuffer(_)
            | RuntimeNodeDesc::ResizeImage(_)
            | RuntimeNodeDesc::AudioInput(_)
            | RuntimeNodeDesc::FFT(_)
            | RuntimeNodeDesc::Volume(_)
            | RuntimeNodeDesc::PerChannel(_)
            | RuntimeNodeDesc::VideoPlayer(_) => &[],
        }
    }

    /// Direct upstream nodes this node reads from (via bind groups, uniform
    /// sources, or input pins). Used by the runtime to build the dependency
    /// graph for topological ordering and version-based cache invalidation.
    pub fn nodes_we_depend_on(&self) -> Vec<RuntimeNodeIndex> {
        match self {
            RuntimeNodeDesc::RenderPass(desc) => {
                let mut deps = Vec::new();
                for bind_group in &desc.bind_groups {
                    bind_group.collect_nodes_we_depend_on(&mut deps);
                }
                deps
            }
            RuntimeNodeDesc::UniformBuffer(desc) => {
                let mut deps = Vec::new();
                for uniform in &desc.uniforms {
                    if let UniformSourceDesc::RuntimeNode { index } = &uniform.source {
                        deps.push(*index);
                    }
                }
                deps
            }
            RuntimeNodeDesc::LoadImage(_) => vec![],
            RuntimeNodeDesc::ResizeImage(desc) => vec![desc.input_node],
            RuntimeNodeDesc::Switcher(_) => vec![],
            RuntimeNodeDesc::Subgraph(desc) => {
                desc.input_pin_sources.iter().flatten().copied().collect()
            }
            RuntimeNodeDesc::AudioInput(_) => vec![],
            RuntimeNodeDesc::FFT(desc) => vec![desc.input_node],
            RuntimeNodeDesc::Volume(desc) => vec![desc.input_node],
            RuntimeNodeDesc::PerChannel(desc) => vec![desc.input_node],
            RuntimeNodeDesc::VideoPlayer(_) => vec![],
        }
    }
}

/// Loads an image from disk into a GPU texture. Hot-reloads on disk changes
/// when `is_hot_reloaded` is set.
#[derive(Debug, Clone)]
pub struct RtnLoadImageDesc {
    pub label: Option<String>,
    // TODO(LoadImage) The "load image" node should have an option to choose if we hot reload or not. By default it should be "Only in Preview", so that when exporting a final project we don't spend time checking
    pub path: PathBuf, // TODO(LoadImage) should be a Variable, so that we can change it with OSC at runtime
    pub is_hot_reloaded: bool,
}

/// Currently reads from the system audio input device; in the future may also read from files.
/// Outputs RuntimeData::MultiChannelBuffer.
/// See `56-ISF Audio.md`.
#[derive(Debug, Clone)]
pub struct RtnAudioInputDesc {
    pub label: Option<String>,
    /// Duration of the audio analysis window.
    /// Determines how many raw samples to read (duration * sample_rate).
    /// Affects visual quality: longer window = smoother volume, better FFT frequency resolution.
    pub input_duration: Duration,
    /// How many samples to output. When smaller than the input window, samples are averaged.
    /// None means output all samples from the input window
    pub output_sample_count: Option<u32>,
}

/// Computes FFT on each channel of a multi-channel buffer.
/// Outputs RuntimeData::MultiChannelBuffer (per-channel magnitude spectrum).
/// If `output_sample_count` is smaller than the FFT output, the spectrum is
/// downsampled by taking the max of each group (preserves frequency peaks,
/// matching the VVISFKit reference implementation).
#[derive(Debug, Clone)]
pub struct RtnFFTDesc {
    pub label: Option<String>,
    pub input_node: RuntimeNodeIndex,
    /// How many frequency bins to output. If smaller than the FFT output (N/2+1),
    /// bins are downsampled by taking the max of each group
    pub output_sample_count: u32,
}

/// Computes the RMS (Root Mean Square) volume of a single-channel Buffer.
/// Accepts Buffer, returns FloatNumber. Use PerChannel to apply to multi-channel data.
/// See `61-Volume Node and FloatNumber.md`.
#[derive(Debug, Clone)]
pub struct RtnVolumeDesc {
    pub label: Option<String>,
    pub input_node: RuntimeNodeIndex,
}

/// Applies an inner node (Buffer -> Buffer or Buffer -> FloatNumber) to each channel of a MultiChannelBuffer.
/// Outputs a MultiChannelBuffer with the same number of channels.
/// See `57-PerChannel Decorator Node.md`.
#[derive(Debug, Clone)]
pub struct RtnPerChannelDesc {
    pub input_node: RuntimeNodeIndex,
    pub inner_node: Box<RuntimeNodeDesc>, // Box is needed because RuntimeNodeDesc -> RtnPerChannelDesc -> RuntimeNodeDesc is recursive, we would have an infinite size type.
}

/// Plays back a video file, decoding frames sequentially with looping.
/// Outputs RuntimeData::Image (one frame per execution).
/// See `66-Video Playback Node.md`.
#[derive(Debug, Clone)]
pub struct RtnVideoPlayerDesc {
    pub label: Option<String>,
    pub path: PathBuf,
    /// The Time variable this video syncs to. Created by the editor specifically for this video node.
    pub time_variable_id: VariableId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_node_depends_on_input_node() {
        let node = RuntimeNodeDesc::ResizeImage(RtnResizeImageDesc {
            label: None,
            input_node: RuntimeNodeIndex(3),
            target_size: ImageSize {
                width: 1920,
                height: 1080,
            },
            behaviour: ResizeBehaviour {
                placement: ResizePlacement::Fit,
                filter: ResizeFilter::Linear,
            },
        });
        assert_eq!(node.nodes_we_depend_on(), vec![RuntimeNodeIndex(3)]);
    }

    #[test]
    fn subgraph_node_depends_on_wired_pins_only() {
        let mut inner = RuntimeGraphDesc::default();
        inner.add_input_pin("primary".to_owned());
        inner.add_input_pin("secondary".to_owned());
        let node = RuntimeNodeDesc::Subgraph(Box::new(RtnSubgraphDesc {
            label: None,
            graph: inner,
            input_pin_sources: vec![Some(RuntimeNodeIndex(2)), None],
        }));
        // `None` pin is skipped; only wired sources appear.
        assert_eq!(node.nodes_we_depend_on(), vec![RuntimeNodeIndex(2)]);
    }
}
