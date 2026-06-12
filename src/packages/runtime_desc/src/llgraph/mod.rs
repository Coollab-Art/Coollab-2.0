//! The low-level graph (`LlGraph`): an everything-is-a-node IR that the compiler
//! produces and that `lower` turns into a runnable
//! `RuntimeGraphDesc`. Nodes split into logic-less `Source`s (folded away at
//! lowering) and computing `Operation`s. See `85-IrGraph and OpList.md`.
//!
//! HACK Lives in `runtime_desc` only transitionally: today the runtime interprets the
//! IR via a `raise`->`lower` round-trip and can't depend on the compiler, so the
//! shared crate is the only place both see it. At chunk D (`lower` targets
//! `OpSequence`, compiler emits `LlGraph` natively, `raise` deleted) `LlGraph` +
//! `lower` move to `compiler` - it's the authoring IR, not something the runtime
//! reads.

mod lower;
mod raise;
pub use lower::lower;
pub use raise::raise;

use crate::prelude::*;
use std::time::Duration;
use values::prelude::{Value, ValueMetadata};
use variables::prelude::{NamedVariable, VariableId};

/// Index of an `LlNode` in `LlGraph::nodes`. Distinct from `RuntimeNodeIndex`:
/// lowering folds source nodes away, so the two index spaces don't line up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LlNodeIndex(pub usize);

/// Coarse expected `Data` category of a pin. Fine-grained Value kinds (Float vs
/// Enum vs Path) are checked at resolution time, not at lowering - so a Float
/// plugged into an Enum pin surfaces when the operation reads it, not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinType {
    Value,
    Image,
    UniformBuffer,
    Buffer,
    MultiChannelBuffer,
}

#[derive(Debug, Clone)]
pub struct InputPin {
    pub name: String,
    pub description: Option<String>,
    pub pin_type: PinType,
    /// Editing affordances (slider range, enum dropdown, ISF default/min/max)
    /// for the authoring UI. NOT needed to resolve the value at runtime - values
    /// self-describe (see `85-IrGraph and OpList.md`).
    pub metadata: Option<ValueMetadata>,
    /// An unplugged `required` pin is a lowering error; an unplugged optional
    /// texture pin lowers to the magenta debug fallback.
    pub required: bool,
}

impl InputPin {
    /// A required pin with no description or editing metadata - the common case
    /// for graph-flow inputs (an image/buffer feeding an operation).
    pub fn required(name: impl Into<String>, pin_type: PinType) -> Self {
        Self {
            name: name.into(),
            description: None,
            pin_type,
            metadata: None,
            required: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OutputPin {
    pub name: String,
    pub description: Option<String>,
    pub pin_type: PinType,
}

impl OutputPin {
    pub fn new(name: impl Into<String>, pin_type: PinType) -> Self {
        Self {
            name: name.into(),
            description: None,
            pin_type,
        }
    }
}

#[derive(Debug, Clone)]
pub enum LlNode {
    Source(SourceNode),
    Operation(OperationNode),
}

/// Surfaces an already-existing ambient value or graph-owned resource; produces
/// no new information, has no `execute`.
#[derive(Debug, Clone)]
pub enum SourceNode {
    Constant(Value),
    Variable(VariableId),
    GraphInput { slot: usize },
    PingPongRead { resource_index: ResourceIndex },
    FlatColor { r: f32, g: f32, b: f32, a: f32 },
}

#[derive(Debug, Clone)]
pub struct OperationNode {
    pub label: Option<String>,
    pub input_pins: Vec<InputPin>,
    pub output_pins: Vec<OutputPin>,
    pub kind: OperationKind,
}

/// The per-operation payload, minus the label (on `OperationNode`) and the
/// source references that become pins + connections. Mirrors the
/// `RuntimeNodeDesc` variants that actually compute (no `GraphInput` - that is a
/// `SourceNode`).
/// TODO(Compiler) should disappear, we shouldn't have both a OperationKind and a RuntimeNodeDesc. A single OperationDesc will do i think.
#[derive(Debug, Clone)]
pub enum OperationKind {
    RenderPass(Box<LlRenderPass>),
    LoadImage {
        is_hot_reloaded: bool,
    },
    /// The fields read blackboard variables / render size ambiently
    /// (`UniformSourceDesc`); those pin-ify in chunk B3, so a UniformBuffer
    /// operation has no input pins yet.
    UniformBuffer {
        size: u32,
        uniforms: Vec<UniformDesc>,
    },
    ResizeImage {
        target_size: ResizeTarget,
    },
    Switcher(LlSwitcher),
    Subgraph(Box<LlGraph>),
    AudioInput {
        input_duration: Duration,
        output_sample_count: Option<u32>,
    },
    FFT {
        output_sample_count: u32,
    },
    AudioVolume,
    /// Runs `inner` once per channel of the buffer feeding the decorator's pin.
    PerChannel(Box<OperationNode>),
    VideoPlayer {
        path: PathBuf,
        time_variable_id: VariableId,
    },
}

/// RenderPass with its bind-group structure preserved, but each entry points at
/// an `OperationNode::input_pins` index instead of inlining a `DataSource`.
#[derive(Debug, Clone)]
pub struct LlRenderPass {
    pub pipeline: RenderPipelineDesc,
    pub bind_groups: Vec<LlBindGroup>,
    pub output_target: OutputTargetDesc,
    pub output_format: wgpu::TextureFormat,
    pub output_size: RenderSizeDesc,
}

#[derive(Debug, Clone)]
pub struct LlBindGroup {
    pub entries: Vec<LlBindGroupEntry>,
}

#[derive(Debug, Clone)]
pub enum LlBindGroupEntry {
    UniformBuffer {
        pin: usize,
    },
    Texture2d {
        pin: usize,
        filter: wgpu::FilterMode,
    },
}

#[derive(Debug, Clone)]
pub struct LlSwitcher {
    pub subgraphs: Vec<LlGraph>,
    pub active_subgraph_variable_id: VariableId,
    pub variables_per_subgraph: Vec<Vec<VariableId>>,
    pub reset_time_on_scene_change_variable_id: VariableId,
}

/// Connection from one node's `OutputPin` to another's `InputPin`. Graph-stored
/// (first-class), so an `InputPin` doesn't know its own source - lowering reads
/// connections to fold each consumed pin into a `DataSource`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub from_node: LlNodeIndex,
    pub from_pin: usize,
    pub to_node: LlNodeIndex,
    pub to_pin: usize,
}

#[derive(Debug, Clone, Default)]
pub struct LlGraph {
    pub nodes: Vec<LlNode>,
    pub connections: Vec<Connection>,
    /// The node + output pin whose value is the graph's final result.
    pub output: Option<(LlNodeIndex, usize)>,
    pub resources: Vec<ResourceDesc>,
    pub variables: Vec<(VariableId, NamedVariable)>,
    /// The graph's external inputs (sub-graphs only), read by `GraphInput` source
    /// nodes via their `slot`. Mirrors `RuntimeGraphDesc::input_pins`.
    pub signature_input_pins: Vec<InputPinDesc>,
}

impl LlGraph {
    pub fn add_node(&mut self, node: LlNode) -> LlNodeIndex {
        let index = LlNodeIndex(self.nodes.len());
        self.nodes.push(node);
        index
    }

    pub fn add_source(&mut self, source: SourceNode) -> LlNodeIndex {
        self.add_node(LlNode::Source(source))
    }

    pub fn add_operation(&mut self, operation: OperationNode) -> LlNodeIndex {
        self.add_node(LlNode::Operation(operation))
    }

    pub fn add_resource(&mut self, resource: ResourceDesc) -> ResourceIndex {
        let index = ResourceIndex(self.resources.len());
        self.resources.push(resource);
        index
    }

    pub fn add_variable(&mut self, id: VariableId, desc: NamedVariable) {
        self.variables.push((id, desc));
    }

    /// Connect `from_node`'s output pin to `to_node`'s input pin.
    pub fn connect(
        &mut self,
        from_node: LlNodeIndex,
        from_pin: usize,
        to_node: LlNodeIndex,
        to_pin: usize,
    ) {
        self.connections.push(Connection {
            from_node,
            from_pin,
            to_node,
            to_pin,
        });
    }

    pub fn set_output(&mut self, node: LlNodeIndex, pin: usize) {
        self.output = Some((node, pin));
    }
}
