//! `Executable`: what the compiler emits and the runtime runs - a set of
//! functions addressed by their content, one of them the entry. A function
//! never nests another: an op that runs one (a switcher's scene, a state's
//! seed, a `HirMatchOption` case) calls it by id through the
//! executor. See `222-Flat Module.md`.

use crate::graph::Key;
use crate::operations::prelude::*;
use crate::tables::{TableCellsSource, TableId};
use crate::value_store::{StoredRead, ValueKey};
use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use utils::{OptionExt, Result, internal_error};

/// A function by its content: the same code is one function wherever it
/// comes from, and two functions with the same id are the same code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DataFunctionId(Key);

/// The code a simulation runs. Every function a function calls is in it: a
/// call cannot dangle (`ExecutableBuilder::add`).
#[derive(Debug, Clone)]
pub struct Executable {
    functions: HashMap<DataFunctionId, Arc<DataFunction>>,
    /// In `functions`: `ExecutableBuilder::finish`, the only constructor, adds it.
    entry: DataFunctionId,
    kept_alive: KeptAlive,
}

/// What a caller keeps alive as long as an executable lives: the units it links, which their
/// holder keeps by weak reference, so it compiles each once for as long as one is in use. Each
/// once, by the address it is held at, however many call sites link it.
#[derive(Clone, Default)]
struct KeptAlive(HashMap<usize, Arc<dyn Any + Send + Sync>>);

impl std::fmt::Debug for KeptAlive {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} kept alive", self.0.len())
    }
}

impl Executable {
    pub fn entry(&self) -> DataFunctionId {
        self.entry
    }

    pub fn entry_function(&self) -> &Arc<DataFunction> {
        #[expect(
            clippy::unwrap_used,
            reason = "`ExecutableBuilder::finish`, the only constructor, adds the entry to `functions`"
        )]
        self.functions.get(&self.entry).unwrap()
    }

    pub fn function(&self, id: DataFunctionId) -> Result<&Arc<DataFunction>> {
        self.functions
            .get(&id)
            .with_internal_context(|| format!("the executable has no function {id:?}"))
    }

    pub fn functions(&self) -> impl Iterator<Item = (DataFunctionId, &Arc<DataFunction>)> {
        self.functions.iter().map(|(id, function)| (*id, function))
    }

    /// The longest audio buffer any function reads.
    pub fn max_audio_input_duration(&self) -> Option<std::time::Duration> {
        self.functions
            .values()
            .flat_map(|function| function.code.operations.iter())
            .filter_map(Operation::audio_input_duration)
            .max()
    }

    /// The tables of its simulation's store its functions read (`TableCellsSource::Stored`): those
    /// its driver fills in.
    pub fn tables_read(&self) -> BTreeSet<TableId> {
        (self.functions.values())
            .flat_map(|function| function.code.operations.iter())
            .filter_map(|operation| match operation {
                Operation::ReadTable(OpReadTable {
                    source: TableCellsSource::Stored { table, .. },
                    ..
                }) => Some(*table),
                _ => None,
            })
            .collect()
    }

    /// Every value the executable's functions read from its simulation's store,
    /// each key once, in an order that does not change between runs: two
    /// functions may read the same one - two units compiled on their own,
    /// each reading an unwired input of one UiNode. An internal error when
    /// two reads of one key declare it differently.
    pub fn stored_reads(&self) -> Result<Vec<&StoredRead>> {
        let mut others: Vec<_> = self
            .functions
            .iter()
            .filter(|(id, _)| **id != self.entry)
            .collect();
        others.sort_by_key(|(id, _)| **id);
        let functions = std::iter::once(self.entry_function())
            .chain(others.into_iter().map(|(_, function)| function));
        let mut declared: HashMap<&ValueKey, &StoredRead> = HashMap::new();
        let mut reads = Vec::new();
        for read in functions.flat_map(|function| function.code.stored_reads.iter()) {
            let Some(first) = declared.get(&read.key) else {
                declared.insert(&read.key, read);
                reads.push(read);
                continue;
            };
            if first.declaration != read.declaration {
                return Err(internal_error!(
                    "two functions of the executable declare the value {} differently: {:?} and {:?}",
                    read.key,
                    first.declaration,
                    read.declaration
                ));
            }
        }
        Ok(reads)
    }
}

/// The functions of an executable being built: a function is added only once
/// every function it calls is, so an executable can never call a missing one.
#[derive(Debug, Default)]
pub struct ExecutableBuilder {
    functions: HashMap<DataFunctionId, Arc<DataFunction>>,
    kept_alive: KeptAlive,
}

impl ExecutableBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The function added under `id`.
    pub fn function(&self, id: DataFunctionId) -> Result<&Arc<DataFunction>> {
        self.functions
            .get(&id)
            .with_internal_context(|| format!("no function {id:?} was added"))
    }

    /// The executable of `entry` and the functions added so far.
    pub fn finish(mut self, entry: impl Into<DataFunction>) -> Result<Executable> {
        let entry = self.add(entry)?;
        Ok(Executable {
            functions: self.functions,
            entry,
            kept_alive: self.kept_alive,
        })
    }

    /// Adds every function of `executable`, a closed set, and returns its
    /// entry's id: linking a unit compiled on its own - a scene, a gated body -
    /// into the executable calling it.
    /// The same code is one function, whichever executable it came from.
    pub fn link(&mut self, executable: &Executable) -> DataFunctionId {
        for (id, function) in executable.functions() {
            self.functions.entry(id).or_insert_with(|| function.clone());
        }
        for holder in executable.kept_alive.0.values() {
            self.keep_alive(holder.clone());
        }
        executable.entry()
    }

    /// Keeps `holder` alive as long as the executable lives: what it links, held elsewhere by weak
    /// reference.
    pub fn keep_alive(&mut self, holder: Arc<dyn Any + Send + Sync>) {
        let address = Arc::as_ptr(&holder).cast::<()>().addr();
        self.kept_alive.0.entry(address).or_insert(holder);
    }

    /// Adds `function`, by its code: adding the same code twice adds it
    /// once, with the origins it was first added with.
    pub fn add(&mut self, function: impl Into<DataFunction>) -> Result<DataFunctionId> {
        let function = function.into();
        function.verify_origins()?;
        function.code.verify_states_declared()?;
        for callee in function.code.callees()? {
            if !self.functions.contains_key(&callee) {
                return Err(internal_error!(
                    "a function calls {callee:?}, which was not added before it (compiler bug)"
                ));
            }
        }
        let id = DataFunctionId(Key::of(&function.code));
        self.functions
            .entry(id)
            .or_insert_with(|| Arc::new(function));
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::CallRate;
    use crate::operations::input_pin::{InputPin, UntypedInputPin};
    use crate::value_store::EntryDeclaration;
    use crate::{NodeId, SceneId};
    use slots::prelude::{NumberValue, Value};
    use slots::{SlotId, SlotPath};
    use std::collections::BTreeMap;

    fn calling(callee: DataFunctionId) -> DataFunctionCode {
        DataFunctionCode {
            operations: vec![Operation::Call(OpCall {
                function: callee,
                arguments: vec![UntypedInputPin {
                    from: Operand::Parameter(0),
                }],
                call_site: None,
                rate: CallRate::EveryFrame,
            })],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER_BUFFER))]),
            ..DataFunctionCode::default()
        }
    }

    #[test]
    fn a_call_to_a_function_not_added_is_refused() {
        let missing = DataFunctionId(Key::of(&"missing"));
        assert!(ExecutableBuilder::new().add(calling(missing)).is_err());
    }

    /// A read of the number `speed` of one UiNode, labelled `label`.
    fn speed(label: &str) -> StoredRead {
        StoredRead {
            key: ValueKey::UnwiredNodeInput {
                scene: SceneId::from_raw(1),
                node: NodeId::new(0, 1),
                slot: SlotPath::of_slot(SlotId::new("speed").unwrap()),
            },
            declaration: EntryDeclaration {
                data_type: DataType::NUMBER,
                label: label.to_owned(),
                default: Value::Number(NumberValue(0.0)),
            },
        }
    }

    /// An executable whose entry and one other function each read the value
    /// `speed` of one UiNode, the other labelling it `other_label`.
    fn reading_speed_twice(other_label: &str) -> Executable {
        let mut executable = ExecutableBuilder::new();
        executable
            .add(DataFunctionCode {
                stored_reads: vec![speed(other_label)],
                ..DataFunctionCode::default()
            })
            .unwrap();
        let entry = DataFunctionCode {
            parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER_BUFFER))]),
            stored_reads: vec![speed("Speed")],
            ..DataFunctionCode::default()
        };
        executable.finish(entry).unwrap()
    }

    /// A value two functions read is one entry of the store.
    #[test]
    fn a_value_two_functions_read_is_one_value() {
        let executable = reading_speed_twice("Speed");
        assert_eq!(executable.stored_reads().unwrap().len(), 1);
    }

    #[test]
    fn two_differing_declarations_of_one_value_are_refused() {
        assert!(reading_speed_twice("Other").stored_reads().is_err());
    }

    /// Kept as one, either declaration would win unseen.
    #[test]
    fn two_functions_differing_only_in_what_a_read_declares_are_two_functions() {
        let reading = |label: &str| DataFunctionCode {
            stored_reads: vec![speed(label)],
            ..DataFunctionCode::default()
        };
        let mut executable = ExecutableBuilder::new();
        let first = executable.add(reading("Speed")).unwrap();
        assert_ne!(executable.add(reading("Other")).unwrap(), first);
    }

    #[test]
    fn the_same_code_added_twice_is_one_function() {
        let mut executable = ExecutableBuilder::new();
        let callee = executable.add(DataFunction::default()).unwrap();
        assert_eq!(executable.add(DataFunction::default()).unwrap(), callee);
        let caller = executable.add(calling(callee)).unwrap();
        assert_ne!(caller, callee);
        assert_eq!(executable.functions.len(), 2);
    }

    #[test]
    fn two_functions_differing_only_in_a_pin_operand_are_two_functions() {
        let flat_color_of = |color: usize| DataFunctionCode {
            operations: vec![Operation::FlatColorImage(OpFlatColorImage {
                color: InputPin::new(Operand::Parameter(color)),
                size: InputPin::new(Operand::Parameter(2)),
                declared_stored: None,
            })],
            parameters: BTreeMap::from([
                (0, Parameter::new(DataType::COLOR)),
                (1, Parameter::new(DataType::COLOR)),
                (2, Parameter::new(DataType::IMAGE_SIZE)),
            ]),
            outputs: vec![DataFunctionOutput::untyped(Operand::Op {
                op: OpIndex(0),
                output: 0,
            })],
            ..DataFunctionCode::default()
        };
        let mut executable = ExecutableBuilder::new();
        assert_ne!(
            executable.add(flat_color_of(0)).unwrap(),
            executable.add(flat_color_of(1)).unwrap()
        );
    }
}
