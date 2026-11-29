use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::{EntryDeclaration, StoredRead, ValueKey};

/// A read of the value `read.key` of the simulation's value store, of the type its declaration
/// gives. Only `DataGraph::stored_read` adds one: a compilation unit reads each key once.
#[derive(Debug, Clone, DataNode)]
pub struct DtnStoredReadDyn {
    /// The value it reads, and what it declares of it, which its unit's
    /// function declares, unless nothing reads the DataNode. Boxed, so the
    /// `IrNode` holding it stays small. See
    /// `138-Variable Declarations on Nodes.md`.
    pub(crate) read: Box<StoredRead>,
}

impl DtnStoredReadDyn {
    /// A read of `key`, declaring it as `declaration` says.
    pub(crate) fn new(key: ValueKey, declaration: EntryDeclaration) -> Self {
        Self {
            read: Box::new(StoredRead { key, declaration }),
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.read.declaration.data_type.clone())
                .producing_cpu_values(),
        ]
    }
}

impl TypedDataNode for DtnStoredReadDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnStoredReadDyn {
    fn into_node(self) -> IrNode {
        IrNode::StoredRead(self)
    }
}

impl DynOutputNode for DtnStoredReadDyn {
    fn data_type(&self) -> DataType {
        self.read.declaration.data_type.clone()
    }
}
