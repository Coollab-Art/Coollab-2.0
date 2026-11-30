use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction, same_as_pin};
use runtime::operations::prelude::*;
use slots::Form;
use utils::{Result, internal_error};

/// What the GPU computed, on the CPU (`OpReadBack`): a buffer - its counted
/// elements when the GPU counted them, a length the CPU then knows - a Table
/// of columns, every column read back in one job, so all of one step and of
/// one length, or a count, as an `Integer`, the one way a count becomes a
/// number the CPU reads. Its readback is a job: a `Live` pull shows the
/// latest one done, an `Await` pull waits for this step's. So its output is
/// optional: nothing before the first readback landed, which its reader
/// says what to do of (`HirMatchOption`, `HirPoolSnapshot`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirReadBack {
    pub label: Option<String>,
    pub data: InputPin<TypedAtConstruction>,
}

impl HirReadBack {
    /// Reads back a `data_type`: a buffer, a Bundle of buffers - a Table,
    /// its table-wide single values passed as they are - or a count. Our bug
    /// otherwise.
    pub fn new(data_type: DataType) -> Result<Self> {
        verify_readable(&data_type)?;
        Ok(Self {
            label: None,
            // Read back as it is.
            data: InputPin::new_typed("data", data_type).with_part_accepts(slots::Accepts::Any),
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.pin_type())
                .with_part_produces(|_| same_as_pin(&self.data.name)),
        ]
    }
}

/// Errs on a `data_type` of any part but buffers and single values, unless it
/// is a count.
fn verify_readable(data_type: &DataType) -> Result<()> {
    if *data_type == DataType::COUNT {
        return Ok(());
    }
    let slot_type = data_type.as_slot().ok_or_else(|| {
        internal_error!("only buffers or a count are read back, not a {data_type}")
    })?;
    for leaf in slot_type.leaf_types() {
        if !matches!(leaf.form(), Form::Value | Form::List) {
            return Err(internal_error!(
                "only buffers or a count are read back, not a {data_type}, which holds a {leaf:?}"
            ));
        }
    }
    Ok(())
}

/// A buffer or a Table read back is the same type, a count an integer, each
/// optional.
impl DynOutputNode for HirReadBack {
    fn pin_type(&self) -> PinType {
        match self.data.pin_type() {
            PinType::Data(data_type) if data_type == DataType::COUNT => {
                DataType::INTEGER.optional().into()
            }
            PinType::Data(data_type) => data_type.optional().into(),
            // `new` types it data.
            function @ PinType::ValueFunction(_) => function,
        }
    }
}

impl IntoIrNode for HirReadBack {
    fn into_node(self) -> IrNode {
        IrNode::ReadBack(self)
    }
}

impl TypedHirNode for HirReadBack {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
