use crate::prelude::*;
use std::time::Duration;
use variables::prelude::VariableId;

/// A single uniform buffer, which may be shared between several render passes.
/// See `6-Uniform Buffer as RuntimeNode.md`.
#[derive(Debug, Clone)]
pub struct RtnUniformBufferDesc {
    pub label: Option<String>,
    pub size: u32,
    pub uniforms: Vec<UniformDesc>,
}

#[derive(Debug, Clone)]
pub struct UniformDesc {
    /// Byte offset inside the buffer.
    pub offset: u32,
    pub source: UniformSourceDesc,
}

/// A single field to extract from a compound variable for a GPU uniform read;
/// `None` in `BlackboardVariable::field` writes the whole variable instead.
/// See `65-Time and FrameIndex Variable Types.md`.
#[derive(Debug, Clone)]
pub enum VariableField {
    Time(TimeField),
    // Date(DateField), // future: extract year, month, etc.
}

/// Which scalar to extract from a `TimeValue` variable.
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
    RenderSize(RenderSizeDesc),
}

/// For deliberate, in-graph resizing to a chosen resolution. This is NOT how
/// the graph output is fit to the requested render size - the runtime does
/// that at the output boundary (`Runtime::render`).
/// See `81-Render Size at the Output Boundary.md`.
#[derive(Debug, Clone)]
pub struct RtnResizeImageDesc {
    pub label: Option<String>,
    pub input_node: RuntimeNodeIndex,
    pub target_size: ResizeTarget,
    pub behaviour: ResizeBehaviourDesc,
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

/// Wraps one `CompiledModule`'s graph as a node in a parent graph. Unlike
/// `RtnSwitcherDesc` (which picks one of several subgraphs from a variable), a
/// Subgraph runs its single subgraph every frame.
/// See `71-Compiled Module and Linker.md`.
#[derive(Debug, Clone)]
pub struct RtnSubgraphDesc {
    /// Used for debugging and GPU resource naming.
    pub label: Option<String>,
    pub graph: RuntimeGraphDesc,
    /// Parent-graph node feeding each pin in `graph.input_pins`. `None` is an
    /// unresolved pin, which the linker's `finalize_for_runtime` rewrites to a
    /// magenta debug fallback.
    pub input_pin_sources: Vec<Option<RuntimeNodeIndex>>,
}

/// Each variant maps to a concrete `Rtn*` runtime node that the runtime materializes.
#[derive(Debug, Clone)]
pub enum RuntimeNodeDesc {
    /// Source node materializing the graph's `execute(inputs)` value at `slot`.
    /// See `84-Pure Node Inputs.md`.
    GraphInput {
        slot: usize,
    },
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
    AudioVolume(RtnAudioVolumeDesc),
    PerChannel(RtnPerChannelDesc),
    VideoPlayer(RtnVideoPlayerDesc),
}

#[derive(Debug, Clone)]
pub struct RtnRenderPassDesc {
    pub label: Option<String>,
    pub pipeline: RenderPipelineDesc,
    pub bind_groups: Vec<BindGroupDesc>,
    pub output_target: OutputTargetDesc,
    pub output_format: wgpu::TextureFormat,
    pub output_size: RenderSizeDesc,
}

impl RtnRenderPassDesc {
    /// Ordered, deduplicated upstream nodes referenced by bind groups; matches
    /// the runtime's gather order for `execute` / `version`.
    pub fn input_nodes(&self) -> Vec<RuntimeNodeIndex> {
        let mut deps = Vec::new();
        for bind_group in &self.bind_groups {
            bind_group.collect_nodes_we_depend_on(&mut deps);
        }
        let mut seen = std::collections::HashSet::new();
        deps.retain(|d| seen.insert(*d));
        deps
    }
}

impl RuntimeNodeDesc {
    pub fn label(&self) -> Option<&str> {
        match self {
            RuntimeNodeDesc::GraphInput { .. } => None,
            RuntimeNodeDesc::RenderPass(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::LoadImage(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::UniformBuffer(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::ResizeImage(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::Switcher(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::Subgraph(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::AudioInput(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::FFT(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::AudioVolume(desc) => desc.label.as_deref(),
            RuntimeNodeDesc::PerChannel(desc) => desc.inner_node.label(),
            RuntimeNodeDesc::VideoPlayer(desc) => desc.label.as_deref(),
        }
    }

    /// For recursive walks over the full graph tree (e.g. finding all audio nodes).
    pub fn subgraphs(&self) -> &[RuntimeGraphDesc] {
        match self {
            RuntimeNodeDesc::Switcher(desc) => &desc.subgraphs,
            RuntimeNodeDesc::Subgraph(desc) => std::slice::from_ref(&desc.graph),
            RuntimeNodeDesc::GraphInput { .. }
            | RuntimeNodeDesc::RenderPass(_)
            | RuntimeNodeDesc::LoadImage(_)
            | RuntimeNodeDesc::UniformBuffer(_)
            | RuntimeNodeDesc::ResizeImage(_)
            | RuntimeNodeDesc::AudioInput(_)
            | RuntimeNodeDesc::FFT(_)
            | RuntimeNodeDesc::AudioVolume(_)
            | RuntimeNodeDesc::PerChannel(_)
            | RuntimeNodeDesc::VideoPlayer(_) => &[],
        }
    }

    /// Direct upstream nodes this node reads from (via bind groups, uniform
    /// sources, or input pins). Used e.g. by the runtime to build the dependency
    /// graph for topological ordering and version-based cache invalidation.
    pub fn nodes_we_depend_on(&self) -> Vec<RuntimeNodeIndex> {
        match self {
            RuntimeNodeDesc::GraphInput { .. } => vec![],
            RuntimeNodeDesc::RenderPass(desc) => desc.input_nodes(),
            RuntimeNodeDesc::UniformBuffer(desc) => {
                // Exhaustive match so a future node-referencing source variant
                // forces this to be updated rather than silently missing the
                // edge. Today neither source reads a node, so a UniformBuffer
                // has no node dependencies.
                for uniform in &desc.uniforms {
                    match &uniform.source {
                        UniformSourceDesc::BlackboardVariable { .. }
                        | UniformSourceDesc::RenderSize(_) => {}
                    }
                }
                Vec::new()
            }
            RuntimeNodeDesc::LoadImage(desc) => {
                let mut deps = Vec::new();
                desc.path.collect_node_we_depend_on(&mut deps);
                deps
            }
            RuntimeNodeDesc::ResizeImage(desc) => vec![desc.input_node],
            RuntimeNodeDesc::Switcher(_) => vec![],
            RuntimeNodeDesc::Subgraph(desc) => {
                desc.input_pin_sources.iter().flatten().copied().collect()
            }
            RuntimeNodeDesc::AudioInput(_) => vec![],
            RuntimeNodeDesc::FFT(desc) => vec![desc.input_node],
            RuntimeNodeDesc::AudioVolume(desc) => vec![desc.input_node],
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
    pub path: DataSource,
    pub is_hot_reloaded: bool,
}

/// Currently reads from the system audio input device; in the future may also read from files.
/// Outputs Data::MultiChannelBuffer.
/// See `56-ISF Audio.md`.
#[derive(Debug, Clone)]
pub struct RtnAudioInputDesc {
    pub label: Option<String>,
    /// Length of the audio analysis window. Longer = smoother volume and better
    /// FFT frequency resolution.
    pub input_duration: Duration,
    /// How many samples to output. When smaller than the input window, samples are averaged.
    /// None means output all samples from the input window
    pub output_sample_count: Option<u32>,
}

/// Computes FFT on each channel of a multi-channel buffer.
/// Outputs Data::MultiChannelBuffer (per-channel magnitude spectrum).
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
/// Accepts Buffer, returns a Float value. Use PerChannel to apply to multi-channel data.
/// See `61-Volume Node and FloatNumber.md`.
#[derive(Debug, Clone)]
pub struct RtnAudioVolumeDesc {
    pub label: Option<String>,
    pub input_node: RuntimeNodeIndex,
}

/// Applies an inner node (Buffer -> Buffer or Buffer -> a Float value) to each channel of a MultiChannelBuffer.
/// Outputs a MultiChannelBuffer with the same number of channels.
/// See `57-PerChannel Decorator Node.md`.
#[derive(Debug, Clone)]
pub struct RtnPerChannelDesc {
    pub input_node: RuntimeNodeIndex,
    pub inner_node: Box<RuntimeNodeDesc>, // Box is needed because RuntimeNodeDesc -> RtnPerChannelDesc -> RuntimeNodeDesc is recursive, we would have an infinite size type.
}

/// Plays back a video file, decoding frames sequentially with looping.
/// Outputs Data::Image (one frame per execution).
/// See `66-Video Playback Node.md`.
#[derive(Debug, Clone)]
pub struct RtnVideoPlayerDesc {
    pub label: Option<String>,
    pub path: PathBuf,
    /// The Time variable this video syncs to.
    pub time_variable_id: VariableId,
}

#[cfg(test)]
mod tests {
    use super::*;
    use utils::ImageSize;
    use values::prelude::EnumValueBridge;

    #[test]
    fn resize_node_depends_on_input_node() {
        let node = RuntimeNodeDesc::ResizeImage(RtnResizeImageDesc {
            label: None,
            input_node: RuntimeNodeIndex(3),
            target_size: ResizeTarget::Fixed(ImageSize {
                width: 1920,
                height: 1080,
            }),
            behaviour: ResizeBehaviourDesc {
                placement: DataSource::Constant(ResizePlacement::Fit.to_value()),
                filter: DataSource::Constant(ResizeFilter::Linear.to_value()),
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
