use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use runtime::{EntryDeclaration, StoredRead, ValueKey};
use slots::prelude::{Value, ValueMetadata};
use std::marker::PhantomData;

/// The erased `StoredRead` payload stored in the graph: a read of the
/// value `read.key` of the simulation's value store, of the type its
/// declaration gives. Built via the typed `DtnStoredRead<T>`, or added as it
/// is when the type is only known at runtime.
#[derive(Debug, Clone, DataNode)]
pub struct DtnStoredReadDyn {
    /// The value it reads, and what it declares of it, which its unit's
    /// function declares, unless nothing reads the DataNode. Boxed, so the
    /// `IrNode` holding it stays small. See
    /// `138-Variable Declarations on Nodes.md`.
    pub read: Box<StoredRead>,
}

impl DtnStoredReadDyn {
    /// A read of `key`, declaring it as `declaration` says.
    pub fn new(key: ValueKey, declaration: EntryDeclaration) -> Self {
        Self {
            read: Box::new(StoredRead { key, declaration }),
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new(
            "output",
            self.read.declaration.data_type.clone(),
        )]
    }
}

/// Goes into either graph with a plain `add_node`, like every other DataNode - the
/// typed `DtnStoredRead<T>` is the statically-known form of the same thing.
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

/// Reads the current value of an entry of the simulation's value store, a
/// `T`.
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
pub struct DtnStoredRead<T: WithDataType> {
    /// See `DtnStoredReadDyn::read`.
    pub read: Box<StoredRead>,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> DtnStoredRead<T> {
    /// A read of `key`, labelled `label`, edited as `editing_spec` says, at
    /// `default` until written.
    pub fn new(key: ValueKey, label: String, default: Value, editing_spec: ValueMetadata) -> Self {
        let declaration = EntryDeclaration {
            data_type: T::data_type(),
            label,
            default,
            editing_spec,
        };
        Self {
            read: DtnStoredReadDyn::new(key, declaration).read,
            data_type: PhantomData,
        }
    }
}

/// A source: no inputs, one output typed by `T` - the same `T::data_type()`
/// `into_node` bakes into the erased payload.
impl<T: WithDataType> DtnStoredRead<T> {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", T::data_type())]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnStoredRead<T> {
    fn into_node(self) -> IrNode {
        IrNode::StoredRead(DtnStoredReadDyn { read: self.read })
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnStoredRead<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
