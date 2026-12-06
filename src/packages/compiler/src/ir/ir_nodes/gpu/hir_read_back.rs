use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{
    InputPin, IntoOutputPin, OutputPin, OutputPinSpec, TypedAtConstruction, same_as_pin,
};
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
    /// What it outputs: a buffer or a Table read back is the same type, a
    /// count an integer, each optional.
    output: DataType,
}

impl HirReadBack {
    /// Reads back a `data_type`: a buffer, a Bundle of buffers - a Table,
    /// its table-wide single values passed as they are - or a count. Our bug
    /// otherwise.
    pub fn new(data_type: DataType) -> Result<Self> {
        verify_readable(&data_type)?;
        let output = if data_type == DataType::COUNT {
            DataType::INTEGER.optional()
        } else {
            data_type.clone().optional()
        };
        Ok(Self {
            label: None,
            // Read back as it is.
            data: InputPin::new_typed("data", data_type)
                .with_part_accepts(slots::AcceptedEncodings::Any),
            output,
        })
    }

    /// [`Self::new`] of what `data` outputs, connected to it.
    pub fn of(data: impl IntoOutputPin) -> Result<Self> {
        let data = data.into_output_pin();
        let mut read_back = Self::new(data.pin_type().into_data_type()?)?;
        read_back.data.connect(data)?;
        Ok(read_back)
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.data_type())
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

impl DataOutputNode for HirReadBack {
    fn data_type(&self) -> DataType {
        self.output.clone()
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
