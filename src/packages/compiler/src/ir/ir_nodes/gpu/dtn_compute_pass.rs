use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::ir_nodes::gpu::{BindingSlot, binding_slot};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, IntoOutputPin, OutputPinSpec, OutputPins};
use runtime::operations::prelude::*;

/// Dispatches one compute shader. Every resource it binds arrives on a pin,
/// and the runtime op builds its bind groups when it runs; codegen checks the
/// bindings cover the pipeline's layouts exactly. A binding the shader writes
/// (`add_written_binding`) consumes a version of its resource and outputs the
/// next, named after the binding - written in place when the pass holds it
/// alone, into a copy otherwise (`225-Ownership and In-Place Writes.md`).
///
/// This node holds no shader, so it resolves no names: group and binding numbers
/// are authored on the slots. `DtnAllInOneComputePass` is the composite that
/// reflects a compute shader and produces them.
#[derive(Debug, Clone, DataNode)]
pub struct DtnComputePass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyComputePipeline>,
    /// Every resource the shader binds, each at its `@group(N) @binding(M)`.
    /// Order-independent for the binding; the written ones are the outputs, in
    /// this order.
    #[data_node(pin_in = "resource")]
    pub(crate) bindings: Vec<BindingSlot>,
    pub workgroup_count_x: InputPin<DtyInt>,
    /// Absent = 1, the identity for a 1D or 2D dispatch.
    pub(crate) workgroup_count_y: Option<InputPin<DtyInt>>,
    pub(crate) workgroup_count_z: Option<InputPin<DtyInt>>,
}

impl DtnComputePass {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind `producer` at `location` for the shader to read, as
    /// `DtnRenderPass::add_binding`.
    pub fn add_read_binding(
        &mut self,
        name: impl Into<String>,
        location: BindingLocation,
        producer: impl IntoOutputPin,
    ) {
        self.bindings
            .push(binding_slot(name, location, BindingAccess::Read, producer));
    }

    /// Bind `producer`, an `Image` (a storage texture) or a `StorageBuffer`,
    /// at `location` for the shader to write; `name` also names the output
    /// holding what the pass wrote (select it later with
    /// `output_pin_named(name)`). `Overwrite` says the content is dead, so a
    /// shared image is replaced rather than copied - only for a storage
    /// texture the shader writes every texel of.
    pub fn add_written_binding(
        &mut self,
        name: impl Into<String>,
        location: BindingLocation,
        mode: WriteMode,
        producer: impl IntoOutputPin,
    ) {
        self.bindings.push(binding_slot(
            name,
            location,
            BindingAccess::Write(mode),
            producer,
        ));
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.bindings
            .iter()
            .filter(|slot| slot.access.is_write())
            .map(|slot| OutputPinSpec::new(slot.name.clone(), slot.resource.data_type()))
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
