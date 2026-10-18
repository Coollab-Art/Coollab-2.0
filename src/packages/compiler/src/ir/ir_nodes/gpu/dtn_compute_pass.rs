use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::ir_nodes::gpu::{BindGroupLayoutSlot, BindGroupSlot};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{ConnectInto, InputPin, OutputPin, OutputPinSpec, OutputPins, connected_pin};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use utils::Result;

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

/// Dispatches one compute shader. Read-only bindings arrive as already-built
/// bind groups, exactly like `DtnRenderPass`; the groups holding storage
/// textures are built by the *runtime op*, which owns those textures, so this
/// node takes their layouts instead. Codegen checks the two sets together cover
/// the pipeline's layout slots exactly once each.
///
/// This node holds no shader, so it resolves no names: group and binding numbers
/// are authored on the slots. `DtnAllInOneComputePass` is the composite that
/// reflects a compute shader and produces them.
#[derive(Debug, Clone, DataNode)]
pub struct DtnComputePass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyComputePipeline>,
    /// Order-independent; each bind group carries the `@group(N)` it is set at.
    #[data_node(pin_in = "bind_group")]
    pub(crate) bind_groups: Vec<BindGroupSlot>,
    /// The layouts of the groups the pass builds itself, one per group index the
    /// storage outputs land in - derived from them by
    /// `connect_storage_group_layouts`, never chosen by the caller.
    #[data_node(pin_in = "layout")]
    pub(crate) storage_group_layouts: Vec<BindGroupLayoutSlot>,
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

    /// Set a bind group at `@group(N)` (pin named `bind_group_N` after it).
    /// Order-independent. Codegen errors on a group the pipeline's layout doesn't
    /// declare, or covered twice.
    pub fn add_bind_group<P: ConnectInto<DtyBindGroup>>(
        &mut self,
        group_index: u32,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(format!("bind_group_{group_index}"), producer);
        self.bind_groups.push(BindGroupSlot {
            group_index,
            bind_group: pin,
        });
        result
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

    /// Connect the layout of every group the storage outputs land in - which
    /// groups those are is fully determined by the outputs already added, so the
    /// caller only answers "the layout for group N", never which groups to ask
    /// about. Call once, after every `add_storage_output`.
    pub fn connect_storage_group_layouts(
        &mut self,
        mut layout_of_group: impl FnMut(u32) -> Result<OutputPin<DtyBindGroupLayout>>,
    ) -> Result<()> {
        let mut group_indices: Vec<u32> = Vec::new();
        for slot in &self.storage_outputs {
            if !group_indices.contains(&slot.output.group_index) {
                group_indices.push(slot.output.group_index);
            }
        }
        for group_index in group_indices {
            let layout = layout_of_group(group_index)?;
            let (pin, ()) = connected_pin(format!("storage_group_layout_{group_index}"), layout);
            self.storage_group_layouts.push(BindGroupLayoutSlot {
                group_index,
                layout: pin,
            });
        }
        Ok(())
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
