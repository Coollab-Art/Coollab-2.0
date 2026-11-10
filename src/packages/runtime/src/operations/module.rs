//! `Module`: what the compiler emits and the runtime runs - a set of
//! functions addressed by their content, one of them the entry. A function
//! never nests another: an op that runs one (a switcher's scene, a state's
//! initial value, a per-channel body) calls it by id through the
//! executor. See `222-Flat Module.md`.

use crate::graph::Key;
use crate::operations::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use utils::{OptionExt, Result, ResultExt, internal_error};
use variables::prelude::{NamedVariable, VariableId};

/// A function by its content: the same code is one function wherever it
/// comes from, and two functions with the same id are the same code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FunctionId(Key);

/// The code a simulation runs. Every function a function calls is in it: a
/// call cannot dangle (`ModuleBuilder::add`).
#[derive(Debug, Clone)]
pub struct Module {
    functions: HashMap<FunctionId, Arc<Function>>,
    /// In `functions`: `ModuleBuilder::finish`, the only constructor, adds it.
    entry: FunctionId,
}

impl Module {
    pub fn entry(&self) -> FunctionId {
        self.entry
    }

    pub fn entry_function(&self) -> &Arc<Function> {
        #[expect(
            clippy::unwrap_used,
            reason = "`ModuleBuilder::finish`, the only constructor, adds the entry to `functions`"
        )]
        self.functions.get(&self.entry).unwrap()
    }

    pub fn function(&self, id: FunctionId) -> Result<&Arc<Function>> {
        self.functions
            .get(&id)
            .with_internal_context(|| format!("the module has no function {id:?}"))
    }

    pub fn functions(&self) -> impl Iterator<Item = (FunctionId, &Arc<Function>)> {
        self.functions.iter().map(|(id, function)| (*id, function))
    }

    /// The longest audio buffer any function reads.
    pub fn max_audio_input_duration(&self) -> Option<std::time::Duration> {
        self.functions
            .values()
            .flat_map(|function| function.operations.iter())
            .filter_map(Operation::audio_input_duration)
            .max()
    }

    /// Every variable the module's functions declare, each id once, in an
    /// order that does not change between runs: two functions may declare the
    /// same one - two scenes compiled on their own from files of the same
    /// name, each reading the ISF builtin `TIME`. An internal error when two
    /// declarations of one id differ.
    // TODO(Variables) two declarations of one id are taken to be one
    // variable: a real per-scene identity would make them distinct.
    pub fn all_variables(&self) -> Result<Vec<&(VariableId, NamedVariable)>> {
        let mut others: Vec<_> = self
            .functions
            .iter()
            .filter(|(id, _)| **id != self.entry)
            .collect();
        others.sort_by_key(|(id, _)| **id);
        let functions = std::iter::once(self.entry_function())
            .chain(others.into_iter().map(|(_, function)| function));
        let mut declared: HashMap<&VariableId, &NamedVariable> = HashMap::new();
        let mut variables = Vec::new();
        for declaration in functions.flat_map(|function| function.variables.iter()) {
            let (id, variable) = declaration;
            let Some(first) = declared.get(id) else {
                declared.insert(id, variable);
                variables.push(declaration);
                continue;
            };
            if !is_same_declaration(first, variable)? {
                return Err(internal_error!(
                    "two functions of the module declare the variable '{id}' differently: {first:?} and {variable:?}"
                ));
            }
        }
        Ok(variables)
    }

    /// The variables `id` and every function it calls, transitively, declare.
    pub fn variables_of(&self, id: FunctionId) -> Result<Vec<VariableId>> {
        let mut variables = Vec::new();
        let mut to_visit = vec![id];
        let mut visited = HashSet::new();
        while let Some(id) = to_visit.pop() {
            if !visited.insert(id) {
                continue;
            }
            let function = self.function(id)?;
            variables.extend(function.variables.iter().map(|(id, _)| id.clone()));
            to_visit.extend(function.callees()?);
        }
        Ok(variables)
    }
}

/// Compared by their serialized form: a variable's metadata has no equality.
fn is_same_declaration(first: &NamedVariable, second: &NamedVariable) -> Result<bool> {
    let serialize = |variable: &NamedVariable| {
        serde_json::to_value(variable)
            .internal_context("could not serialize a variable's declaration")
    };
    Ok(serialize(first)? == serialize(second)?)
}

/// The functions of a module being built: a function is added only once
/// every function it calls is, so a module can never call a missing one.
#[derive(Debug, Default)]
pub struct ModuleBuilder {
    functions: HashMap<FunctionId, Arc<Function>>,
}

impl ModuleBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The function added under `id`.
    pub fn function(&self, id: FunctionId) -> Result<&Arc<Function>> {
        self.functions
            .get(&id)
            .with_internal_context(|| format!("no function {id:?} was added"))
    }

    /// The module of `entry` and the functions added so far.
    pub fn finish(mut self, entry: Function) -> Result<Module> {
        let entry = self.add(entry)?;
        Ok(Module {
            functions: self.functions,
            entry,
        })
    }

    /// Adds every function of `module`, a closed set, and returns its entry's
    /// id: linking a scene compiled on its own into the module calling it.
    /// The same code is one function, whichever module it came from.
    pub fn link(&mut self, module: &Module) -> FunctionId {
        for (id, function) in module.functions() {
            self.functions.entry(id).or_insert_with(|| function.clone());
        }
        module.entry()
    }

    /// Adds `function`, by its content: adding the same code twice adds it
    /// once.
    pub fn add(&mut self, function: Function) -> Result<FunctionId> {
        function.verify_states_declared()?;
        for callee in function.callees()? {
            if !self.functions.contains_key(&callee) {
                return Err(internal_error!(
                    "a function calls {callee:?}, which was not added before it (compiler bug)"
                ));
            }
        }
        let id = FunctionId(Key::of(&function));
        self.functions
            .entry(id)
            .or_insert_with(|| Arc::new(function));
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::input_pin::InputPin;
    use std::collections::BTreeMap;
    use values::prelude::{TimeMetadata, TimeValue, ValueWithMetadata};

    fn calling(callee: FunctionId) -> Function {
        Function {
            operations: vec![Operation::PerChannel(OpPerChannel {
                label: None,
                audio: InputPin::new(OutputPinRef::Source(SourceIndex(0))),
                body: callee,
            })],
            sources: vec![Source::GraphInput {
                slot: 0,
                data_type: DataType::Buffer,
            }],
            output: None,
            variables: vec![],
            states: BTreeMap::new(),
        }
    }

    #[test]
    fn a_call_to_a_function_not_added_is_refused() {
        let missing = FunctionId(Key::of(&"missing"));
        assert!(ModuleBuilder::new().add(calling(missing)).is_err());
    }

    /// A module whose entry and one other function each declare the variable
    /// `TIME` of `trail.fs`, the other's named `other_name`.
    fn declaring_time_twice(other_name: &str) -> Module {
        let time = |name: &str| {
            (
                VariableId::stable("Time", "trail.fs", "TIME"),
                NamedVariable {
                    name: name.to_owned(),
                    value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
                },
            )
        };
        let mut module = ModuleBuilder::new();
        module
            .add(Function {
                variables: vec![time(other_name)],
                ..Function::default()
            })
            .unwrap();
        let entry = Function {
            sources: vec![Source::GraphInput {
                slot: 0,
                data_type: DataType::Buffer,
            }],
            variables: vec![time("Time")],
            ..Function::default()
        };
        module.finish(entry).unwrap()
    }

    /// A variable two functions declare is registered once, which a
    /// blackboard requires.
    #[test]
    fn a_variable_two_functions_declare_is_one_variable() {
        let module = declaring_time_twice("Time");
        assert_eq!(module.all_variables().unwrap().len(), 1);
    }

    #[test]
    fn two_differing_declarations_of_one_variable_are_refused() {
        assert!(declaring_time_twice("Other").all_variables().is_err());
    }

    #[test]
    fn the_same_code_added_twice_is_one_function() {
        let mut module = ModuleBuilder::new();
        let callee = module.add(Function::default()).unwrap();
        assert_eq!(module.add(Function::default()).unwrap(), callee);
        let caller = module.add(calling(callee)).unwrap();
        assert_ne!(caller, callee);
        assert_eq!(module.functions.len(), 2);
    }

    #[test]
    fn two_functions_differing_only_in_a_pin_source_are_two_functions() {
        let flat_color_of = |color: usize| Function {
            operations: vec![Operation::FlatColorImage(OpFlatColorImage {
                label: None,
                color: InputPin::new(OutputPinRef::Source(SourceIndex(color))),
                size: InputPin::new(OutputPinRef::Source(SourceIndex(2))),
            })],
            sources: vec![
                Source::GraphInput {
                    slot: 0,
                    data_type: DataType::Color,
                },
                Source::GraphInput {
                    slot: 1,
                    data_type: DataType::Color,
                },
                Source::RenderSize,
            ],
            output: Some(FunctionOutput::untyped(OutputPinRef::Operation {
                op: OpIndex(0),
                output: 0,
            })),
            ..Function::default()
        };
        let mut module = ModuleBuilder::new();
        assert_ne!(
            module.add(flat_color_of(0)).unwrap(),
            module.add(flat_color_of(1)).unwrap()
        );
    }
}
