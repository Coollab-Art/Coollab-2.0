use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use runtime::{EntryDeclaration, StoredRead, ValueKey};

/// A read of the value `read.key` of the simulation's value store, of the type its declaration
/// gives. Only `HirGraph::stored_read` adds one: a compilation unit reads each key once.
#[derive(Debug, Clone, HirNode)]
pub struct HirStoredReadDyn {
    /// The value it reads, and what it declares of it, which its unit's
    /// function declares, unless nothing reads the HirNode. Boxed, so the
    /// `IrNode` holding it stays small. See
    /// `138-Variable Declarations on Nodes.md`.
    pub(crate) read: Box<StoredRead>,
}

impl HirStoredReadDyn {
    /// A read of `key`, declaring it as `declaration` says.
    pub(crate) fn new(key: ValueKey, declaration: EntryDeclaration) -> Self {
        Self {
            read: Box::new(StoredRead { key, declaration }),
        }
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.read.declaration.data_type.clone())
                .producing_cpu_values(),
        ]
    }
}

impl TypedHirNode for HirStoredReadDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirStoredReadDyn {
    fn into_node(self) -> IrNode {
        IrNode::StoredRead(self)
    }
}

impl DataOutputNode for HirStoredReadDyn {
    fn data_type(&self) -> DataType {
        self.read.declaration.data_type.clone()
    }
}
