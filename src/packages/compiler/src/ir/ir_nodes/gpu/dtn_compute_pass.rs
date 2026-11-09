use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::ir_nodes::gpu::{BindingSlot, binding_slot};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, IntoOutputPin, NodeIndex, OutputPin, OutputPinSpec, OutputPins};
use runtime::operations::prelude::*;

/// Dispatches one compute shader. Every resource it binds arrives on a pin,
/// and the runtime op builds its bind groups when it runs; codegen checks the
/// bindings cover the pipeline's layouts exactly. A binding the shader writes
/// (`add_written_storage_texture`, `add_written_storage_buffer`) consumes a
/// version of its resource and outputs the next, named after the binding -
/// written in place when the pass holds it alone, into a copy otherwise
/// (`225-Ownership and In-Place Writes.md`).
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
    // Absent = 1: the identity for a lower-dimensional dispatch.
    pub(crate) workgroup_count_y: Option<InputPin<DtyInt>>,
    pub(crate) workgroup_count_z: Option<InputPin<DtyInt>>,
}

impl DtnComputePass {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind `producer` at `location` for the shader to read.
    pub fn add_read_binding(
        &mut self,
        name: impl Into<String>,
        location: BindingLocation,
        producer: impl IntoOutputPin,
    ) {
        self.bindings
            .push(binding_slot(name, location, BindingAccess::Read, producer));
    }

    /// Bind the storage texture `image` at `location` for the shader to
    /// write; `name` also names the output holding what the pass wrote
    /// (select it later with `output_pin_named(name)`). `Overwrite` says the
    /// content is dead, so a shared image is replaced rather than copied -
    /// only for a texture the shader writes every texel of.
    pub fn add_written_storage_texture(
        &mut self,
        name: impl Into<String>,
        location: BindingLocation,
        mode: WriteMode,
        image: OutputPin<DtyImage>,
    ) {
        self.bindings.push(binding_slot(
            name,
            location,
            BindingAccess::Write(mode),
            image,
        ));
    }

    /// Bind the storage `buffer` at `location` for the shader to write, as
    /// `add_written_storage_texture`. Always an update: WGSL has no
    /// write-only storage buffer, so the shader may read what is there.
    pub fn add_written_storage_buffer(
        &mut self,
        name: impl Into<String>,
        location: BindingLocation,
        buffer: OutputPin<DtyStorageBuffer>,
    ) {
        self.bindings.push(binding_slot(
            name,
            location,
            BindingAccess::Write(WriteMode::Update),
            buffer,
        ));
    }

    /// Bind resolved `slots` (`BindGroupLayouts::resolve_group_bindings`),
    /// read and written alike.
    pub fn add_bindings(&mut self, slots: Vec<BindingSlot>) {
        self.bindings.extend(slots);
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
        let outputs = OutputPins::at_node(NodeIndex(graph.nodes.len()), &self.output_pin_specs());
        graph.add_erased_node(self.into_node());
        outputs
    }
}
