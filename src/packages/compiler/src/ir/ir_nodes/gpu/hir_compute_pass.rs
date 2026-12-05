use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::ir_nodes::gpu::BindingSlot;
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, OutputPins, same_as_pin};
use runtime::operations::prelude::*;
use utils::{Result, internal_error};

/// Dispatches one compute shader. Every resource it binds arrives on a pin,
/// and the runtime op builds its bind groups when it runs; codegen checks the
/// bindings cover the pipeline's layouts exactly. A binding the shader writes
/// consumes a version of its resource and outputs the next, named after the binding -
/// written in place when the pass holds it alone, into a copy otherwise
/// (`225-Ownership and In-Place Writes.md`).
///
/// This HirNode holds no shader, so it resolves no names: group and binding numbers
/// are authored on the slots. `HirAllInOneComputePass` is the composite that
/// reflects a compute shader and produces them.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirComputePass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyComputePipeline>,
    /// Every resource the shader binds, each at its `@group(N) @binding(M)`.
    /// Order-independent for the binding; the written ones are the outputs, in
    /// this order.
    #[hir_node(pin_in = "resource")]
    pub(crate) bindings: Vec<BindingSlot>,
    /// How many invocations to run, not workgroups: the runtime divides by
    /// `workgroup_size`, on the GPU for a count only known there, which
    /// dispatches indirectly (`OpComputePass`).
    pub invocation_count_x: InputPin<DtyCount>,
    // Absent = 1: the identity for a lower-dimensional dispatch.
    pub(crate) invocation_count_y: Option<InputPin<DtyCount>>,
    pub(crate) invocation_count_z: Option<InputPin<DtyCount>>,
    /// The shader's `@workgroup_size`, which a hand-assembled graph keeps in
    /// step with its pipeline's shader.
    pub(crate) workgroup_size: [u32; 3],
    /// Refused unless its shader computes its index from rows of workgroups.
    pub workgroups_past_limit: WorkgroupsPastLimit,
}

impl HirComputePass {
    /// Dispatching a shader of `workgroup_size`, its `@workgroup_size`: our
    /// bug when a dimension is 0.
    pub fn new(workgroup_size: [u32; 3]) -> Result<Self> {
        if workgroup_size.contains(&0) {
            return Err(internal_error!(
                "a compute pass of workgroups of {workgroup_size:?}: a workgroup holds at least one invocation per dimension"
            ));
        }
        Ok(hir_compute_pass_with_pins!({
            label: None,
            bindings: Vec::new(),
            workgroup_size,
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        }))
    }

    /// Bind resolved `slots` (`BindGroupLayouts::resolve_group_bindings`),
    /// read and written alike.
    pub fn add_bindings(&mut self, slots: Vec<BindingSlot>) {
        self.bindings.extend(slots);
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.bindings
            .iter()
            .filter(|slot| slot.access.is_write())
            // Each written resource is the one bound, written into.
            .map(|slot| {
                OutputPinSpec::new(slot.name.clone(), slot.resource.pin_type())
                    .with_part_produces(|_| same_as_pin(&slot.resource.name))
            })
            .collect()
    }
}

/// Multi-output: `add_node` hands back a `OutputPins`; select an output with
/// `output_pin_named(name)` (or `output_pin()` when there is exactly one).
/// See `125-Multi-Output Operations.md`.
impl IntoIrNode for HirComputePass {
    fn into_node(self) -> IrNode {
        IrNode::ComputePass(Box::new(self))
    }
}

impl TypedHirNode for HirComputePass {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
