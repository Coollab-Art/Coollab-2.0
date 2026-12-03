//! `DataFunction`: one function of an `Executable`, wgpu-free, flat and
//! topologically ordered. Operations are the executed/cached
//! sequence; what enters from elsewhere (constants, parameters, the values
//! of its simulation's store) is read through an `Operand`, resolved on reference. A *gated*
//! container's body is its own compilation unit, a function of the
//! executable the container calls by id. See `85-IrGraph and OpList.md` and
//! `222-Flat Module.md`.

use crate::operations::prelude::*;
use crate::value_store::StoredRead;
use slots::prelude::Value;
use slots::{InheritedRole, Role};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, internal_error};

/// A function: its code, all its id is made of, and what names its ops,
/// which is not.
#[derive(Debug, Clone, Default)]
pub struct DataFunction {
    pub code: DataFunctionCode,
    /// By op, parallel to `code.operations`.
    pub origins: Vec<OpOrigin>,
}

/// What a function computes: two functions of one code are one function
/// (`DataFunctionId`), whatever their origins.
#[derive(Debug, Clone, Default)]
pub struct DataFunctionCode {
    /// Operands before consumers: an op only reads ops before it, which the
    /// runtime verifies. Indexed by `OpIndex`.
    pub operations: Vec<Operation>,
    /// By op, parallel to `operations`, the data type of each of its outputs,
    /// in order: its IrNode's output parts. What a load knows of an op's
    /// outputs before it runs (`DataFunctionCode::makes_device_objects`).
    pub output_types: Vec<Vec<DataType>>,
    /// The values baked into it, read through `Operand::Constant`.
    pub constants: Vec<Value>,
    /// The parameters it reads, by position, through `Operand::Parameter`.
    /// A parameter nothing reads has no entry.
    pub parameters: BTreeMap<usize, Parameter>,
    /// The values it reads from its simulation's store, through
    /// `Operand::Stored`, each with what it declares of it: what seeds the
    /// store (`Executable::stored_reads`).
    pub stored_reads: Vec<StoredRead>,
    /// What it returns, in order: a caller reads each by its index.
    pub outputs: Vec<DataFunctionOutput>,
    /// The states its `StateRead`s and `StateWrite`s reach, each declared
    /// once (`227-State Node.md`).
    pub states: BTreeMap<StateId, StateDeclaration>,
}

/// Where an op came from, for whoever shows it: only what is true for every
/// placement of its function, since two placements may share one - a label,
/// later the HirNode it was lowered from - never a UiNode. Two functions
/// identical but for their origins are one function (`DataFunctionId`), keeping
/// the origins of whichever compiled first: what locates a UiNode is the call
/// path (`OpCall::call_site`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpOrigin {
    /// What the author called it, if anything.
    pub label: Option<String>,
}

/// Its type, the role it plays, if any, and the name of the input it reads,
/// if a graph declared one: the driver gives each of the entry function's
/// parameters its value by its role (`249-Role Parameters.md`), and the
/// root's own inputs by their names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Parameter {
    pub data_type: DataType,
    pub role: Option<Role>,
    pub name: Option<String>,
}

impl Parameter {
    pub fn new(data_type: DataType) -> Self {
        Self {
            data_type,
            role: None,
            name: None,
        }
    }

    pub fn inherited_role(&self) -> Option<&InheritedRole> {
        self.role.as_ref()?.inherited()
    }

    /// The input named `name`.
    pub fn named(self, name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..self
        }
    }
}

/// What a function returns: the pin holding it, and its data type, which a
/// call checks its argument types and its own against.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DataFunctionOutput {
    pub from: Operand,
    pub data_type: DataType,
}

#[cfg(test)]
impl DataFunctionOutput {
    /// For a function a test builds by hand: only codegen reads an output's
    /// data type, never the runtime, so any one serves.
    pub(crate) fn untyped(from: Operand) -> Self {
        Self {
            from,
            data_type: DataType::COLOR_IMAGE,
        }
    }
}

/// The code: operations and their output types, constants, parameters, the
/// values it reads and what it declares of each, outputs and states, and how
/// each op's pins are wired - which an op's hash leaves out but which tells
/// two functions apart. A read's whole declaration, though only its type shapes the code:
/// two functions declaring one value differently stay two, so the
/// executable sees the conflict (`Executable::stored_reads`) rather than
/// keeping either. A stored value enters a cache key when an
/// `Operand::Stored` is read.
impl std::hash::Hash for DataFunctionCode {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        let DataFunctionCode {
            operations,
            output_types,
            constants,
            parameters,
            stored_reads,
            outputs,
            states,
        } = self;
        operations.hash(hasher);
        output_types.hash(hasher);
        constants.hash(hasher);
        parameters.hash(hasher);
        stored_reads.hash(hasher);
        outputs.hash(hasher);
        states.hash(hasher);
        for operation in operations {
            operation.inputs().hash(hasher);
        }
    }
}

impl DataFunction {
    /// Appends `operation`, whose outputs are of `output_types`, named by
    /// `origin`.
    pub fn add_operation(
        &mut self,
        operation: Operation,
        output_types: Vec<DataType>,
        origin: OpOrigin,
    ) -> OpIndex {
        let index = OpIndex(self.code.operations.len());
        self.code.operations.push(operation);
        self.code.output_types.push(output_types);
        self.origins.push(origin);
        index
    }

    /// What errors, jobs and GPU objects name its op `op` by: its label,
    /// else its kind (`Render Pass`).
    pub fn display_label(&self, op: OpIndex) -> Result<&str> {
        let operation = (self.code.operations.get(op.0))
            .with_internal_context(|| format!("the function has no op {op:?}"))?;
        Ok(self.label(op).unwrap_or_else(|| operation.into()))
    }

    /// What the author called its op `op`, if anything.
    pub fn label(&self, op: OpIndex) -> Option<&str> {
        self.origins.get(op.0)?.label.as_deref()
    }

    /// One origin and one list of output types per op.
    pub(crate) fn verify_parallel_to_ops(&self) -> Result<()> {
        let count = self.code.operations.len();
        if self.origins.len() != count || self.code.output_types.len() != count {
            return Err(internal_error!(
                "a function has {count} ops but {} origins and {} lists of output types (compiler bug)",
                self.origins.len(),
                self.code.output_types.len()
            ));
        }
        Ok(())
    }
}

/// A function no origin names, as an executable built by hand makes: each op
/// named by its kind. An op left untyped, past the types the test gave,
/// outputs no type: it makes no device object
/// (`DataFunctionCode::makes_device_objects`), the one thing the runtime reads
/// the types for.
#[cfg(test)]
impl From<DataFunctionCode> for DataFunction {
    fn from(mut code: DataFunctionCode) -> Self {
        code.output_types.resize(code.operations.len(), Vec::new());
        Self {
            origins: vec![OpOrigin::default(); code.operations.len()],
            code,
        }
    }
}

#[cfg(test)]
impl DataFunction {
    /// A function built by hand, its ops named by `origins`, in order.
    pub(crate) fn named(code: DataFunctionCode, origins: Vec<OpOrigin>) -> Self {
        Self {
            origins,
            ..Self::from(code)
        }
    }
}

impl DataFunctionCode {
    pub fn add_constant(&mut self, value: Value) -> Operand {
        self.constants.push(value);
        Operand::Constant(ConstantIndex(self.constants.len() - 1))
    }

    pub fn add_stored_read(&mut self, read: StoredRead) -> Operand {
        self.stored_reads.push(read);
        Operand::Stored(StoredReadIndex(self.stored_reads.len() - 1))
    }

    pub fn constant(&self, index: ConstantIndex) -> Result<&Value> {
        self.constants
            .get(index.0)
            .with_internal_context(|| format!("the function has no constant {index:?}"))
    }

    pub fn stored_read(&self, index: StoredReadIndex) -> Result<&StoredRead> {
        self.stored_reads
            .get(index.0)
            .with_internal_context(|| format!("the function reads no stored value {index:?}"))
    }

    /// Whether its op `op` outputs device objects alone
    /// (`Plumbing::is_device_object`).
    pub(crate) fn makes_device_objects(&self, op: OpIndex) -> bool {
        self.output_types
            .get(op.0)
            .is_some_and(|types| !types.is_empty() && types.iter().all(DataType::is_device_object))
    }

    /// The pin holding each of its outputs, in order.
    pub fn output_pins(&self) -> impl Iterator<Item = Operand> + '_ {
        self.outputs.iter().map(|output| output.from)
    }

    pub fn state(&self, id: StateId) -> Result<&StateDeclaration> {
        self.states
            .get(&id)
            .with_internal_context(|| format!("the function declares no state {id:?}"))
    }

    /// What the calls of its op `op` run.
    pub fn callees_of(&self, op: OpIndex) -> Result<Callees> {
        self.operations
            .get(op.0)
            .with_internal_context(|| format!("the function has no op {op:?}"))?
            .callees(self)
    }

    /// Every function this one calls: its ops' callees and each state's
    /// seed.
    pub fn callees(&self) -> Result<Vec<DataFunctionId>> {
        let mut callees = Vec::new();
        for operation in &self.operations {
            callees.extend(operation.callees(self)?.into_functions());
        }
        callees.extend(self.states.values().map(|state| state.seed));
        Ok(callees)
    }

    /// Every state op reaches a state the function declares.
    pub(crate) fn verify_states_declared(&self) -> Result<()> {
        for operation in &self.operations {
            let id = match operation {
                Operation::StateRead(read) => read.id,
                Operation::StateWrite(write) => write.id,
                _ => continue,
            };
            if !self.states.contains_key(&id) {
                return Err(internal_error!(
                    "an op reaches the state {id:?}, which its function does not declare (compiler bug)"
                ));
            }
        }
        Ok(())
    }
}
