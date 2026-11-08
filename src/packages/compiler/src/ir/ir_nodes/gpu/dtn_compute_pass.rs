use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::ir_nodes::gpu::{BindingLocation, BindingSlot};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{ConnectInto, InputPin, IntoOutputPin, OutputPinSpec, OutputPins, connected_pin};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Where a storage texture binds and what it holds - everything about the target
/// except its size, which is a pin. A struct rather than three `add_storage_output`
/// arguments because `group_index` and `binding` are both bare `u32`s: adjacent
/// and silently swappable at a call site.
#[derive(Debug, Clone, Copy)]
pub struct StorageOutput {
    pub group_index: u32,
    pub binding: u32,
    pub format: wgpu::TextureFormat,
}

/// One `texture_storage_2d` the pass writes through, and the image it outputs.
/// The pass allocates the texture rather than taking it on a pin, so it cannot
/// accumulate into an existing image - see `154-Compute Storage Outputs.md`.
#[derive(Debug, Clone)]
pub struct StorageOutputSlot {
    pub output: StorageOutput,
    pub size: InputPin<DtyImageSize>,
}

/// Dispatches one compute shader. The resources it reads arrive on pins,
/// exactly like `DtnRenderPass`'s; the storage textures it writes are allocated
/// by the *runtime op*, which builds every bind group when it runs. Codegen
/// checks the two sets together cover the pipeline's layouts exactly.
///
/// This node holds no shader, so it resolves no names: group and binding numbers
/// are authored on the slots. `DtnAllInOneComputePass` is the composite that
/// reflects a compute shader and produces them.
#[derive(Debug, Clone, DataNode)]
pub struct DtnComputePass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyComputePipeline>,
    /// Every resource the shader reads, each at its `@group(N) @binding(M)`.
    /// Order-independent, like `DtnRenderPass`'s.
    #[data_node(pin_in = "resource")]
    pub(crate) bindings: Vec<BindingSlot>,
    /// Each one's name becomes the matching output pin's name.
    #[data_node(pin_in = "size")]
    pub(crate) storage_outputs: Vec<StorageOutputSlot>,
    pub workgroup_count_x: InputPin<DtyInt>,
    /// Absent = 1, the identity for a 1D or 2D dispatch.
    pub(crate) workgroup_count_y: Option<InputPin<DtyInt>>,
    pub(crate) workgroup_count_z: Option<InputPin<DtyInt>>,
}

impl DtnComputePass {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind `producer` at `location`, as `DtnRenderPass::add_binding`.
    pub fn add_binding(
        &mut self,
        name: impl Into<String>,
        location: BindingLocation,
        producer: impl IntoOutputPin,
    ) {
        self.bindings.push(BindingSlot {
            location,
            resource: InputPin::new_connected(name, producer),
        });
    }

    /// Add a storage texture the pass allocates and writes through. `name` also
    /// names the matching output pin (select it later with
    /// `output_pin_named(name)`); the pin created here is the target's *size*.
    pub fn add_storage_output<P: ConnectInto<DtyImageSize>>(
        &mut self,
        name: impl Into<String>,
        output: StorageOutput,
        size_producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(name, size_producer);
        self.storage_outputs
            .push(StorageOutputSlot { output, size: pin });
        result
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.storage_outputs
            .iter()
            .map(|slot| OutputPinSpec::new(slot.size.name.clone(), DataType::Image))
            .collect()
    }
}

/// Multi-output: `add_node` hands back a `OutputPins`; select an output with
/// `output_pin_named(name)` (or `output_pin()` when there is exactly one).
/// See `125-Multi-Output Operations.md`.
impl IntoIrNode for DtnComputePass {
    fn into_node(self) -> IrNode {
        IrNode::ComputePass(Box::new(self))
    }
}

impl TypedDataNode for DtnComputePass {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let node = self.into_node();
        let index = graph.add_erased_node(node.clone());
        OutputPins::of_node(index, &node)
    }
}
