mod call_pull;
mod carry_over;
mod loaded_function;
mod state;
#[cfg(test)]
mod tests;

pub(crate) use call_pull::{DecidedCall, DecidedCalls, OpDecision, deduplicated, make_call};
pub use state::PullKind;
pub use state::{CallPath, ENTRY_PLACEMENT};
pub(crate) use state::{CallingOp, SimulationState, StateAccess};

use crate::graph::pin_resolver::CallArgument;
use crate::jobs::{InlineSpawn, JobTable, ModeKind, PullJobs};
use crate::operations::{DataFunctionId, Executable};
use crate::prelude::*;
use crate::runtime_handle::RuntimeHandle;
use crate::tables::AuthoredTables;
use crate::value_store::ValueStore;
use crate::{ArgumentProvider, EntryParameter};
use call_pull::{CallPull, PullScope, StoreAccess};
use loaded_function::LoadedFunction;
use slots::{Form, SlotType};
use std::collections::BTreeMap;
use utils::ignore_poison;

/// An `Executable` ready to run: each function planned, its constant ops warmed.
/// How a pull runs is on `CallPull`.
#[derive(Debug)]
pub struct LoadedExecutable {
    executable: Arc<Executable>,
    functions: HashMap<DataFunctionId, LoadedFunction>,
    /// The ops the warm-up ran, by function: what a test checks the warm-up
    /// against.
    // TODO(Runtime) A debug window listing them is the viewer `Debug
    // Option.md` wants for the executor, with `SimulationState::executed`.
    warmed: Vec<(DataFunctionId, OpIndex)>,
}

/// What a `Pulled::Ready` carries of each output: its data, keyed, and what
/// degrades it.
#[derive(Debug, Clone)]
pub(crate) struct PulledOutput {
    pub data: KeyedData,
    pub warnings: Vec<Error>,
}

/// What a pull gave.
#[derive(Debug)]
pub(crate) enum Pulled {
    Ready {
        /// One per output of the function, those its caller does not read -
        /// and every one of a step half's - `None`.
        outputs: Vec<Option<PulledOutput>>,
        /// What each op it ran or planned warned of, located on the calls
        /// it crossed, each once: its outputs' warnings, but for those of an
        /// output kept from an earlier pull, and what degrades what no
        /// output shows - a step half, a sink, a call's substeps.
        warnings: Vec<Error>,
    },
    /// An output it computes waits on a job, and nothing stands in for it.
    Pending,
}

/// What an op running inside a call reaches of its simulation: the
/// executable to call into, and the state kept under its call path - to change in a
/// step, to read in a render.
pub struct CallScope<'a> {
    pub(crate) executable: &'a LoadedExecutable,
    /// The function the call runs: what declares its states.
    pub(crate) function: &'a DataFunction,
    /// The identity of each of its states' seeds (`seed_stamp`).
    pub(crate) seed_identities: &'a SeedIdentities,
    pub(crate) state: StateAccess<'a>,
    pub(crate) path: CallPath,
    pub(crate) op: OpIndex,
}

impl LoadedExecutable {
    /// `executable`, loaded through `runtime` for the simulation of `state`,
    /// which the warm-up keys its ops for: a file read with no content hash
    /// is keyed by its simulation, which then finds it done.
    pub(crate) fn load(
        runtime: &RuntimeHandle,
        executable: Arc<Executable>,
        state: &mut SimulationState,
    ) -> Result<Self> {
        let mut functions = HashMap::new();
        for (id, _) in executable.functions() {
            load_function(&executable, id, &mut functions)?;
        }
        let mut loaded = Self {
            executable,
            functions,
            warmed: Vec::new(),
        };
        loaded.warmed = loaded.warm_up(runtime, state)?;
        Ok(loaded)
    }

    pub fn executable(&self) -> &Arc<Executable> {
        &self.executable
    }

    /// The ops of the entry function the warm-up ran.
    #[cfg(test)]
    pub(crate) fn warmed_ops(&self) -> Vec<OpIndex> {
        self.warmed
            .iter()
            .filter(|(function, _)| *function == self.executable.entry())
            .map(|(_, op)| *op)
            .collect()
    }

    fn function(&self, id: DataFunctionId) -> Result<&LoadedFunction> {
        self.functions
            .get(&id)
            .with_internal_context(|| format!("the executable has no function {id:?}"))
    }

    pub(crate) fn parameters_of(&self, id: DataFunctionId) -> Result<&BTreeMap<usize, Parameter>> {
        Ok(&self.function(id)?.function.code.parameters)
    }

    /// Runs, in one frame, every function's ops of constant inputs
    /// (`is_warmable`) whose output is kept, published or a root, and not
    /// already in the store, with the operands they need, and the entry's
    /// calls of constant arguments to functions that read nothing a frame
    /// provides: their memory is the simulation's, under the path a frame
    /// calls them at. The first render
    /// finds them done, and the slow ones (a shader compile, 100 ms+ for a
    /// big graph and seconds through DX12's compiler, a file read, an image
    /// decode) happen where the executable is loaded. What another simulation
    /// already published is not run again. See the vault's
    /// `Graph Warm-Up.md`, `217-Instantiation Off the UI Thread.md` and
    /// `219-Cache Store.md`.
    fn warm_up(
        &self,
        runtime: &RuntimeHandle,
        state: &mut SimulationState,
    ) -> Result<Vec<(DataFunctionId, OpIndex)>> {
        // These ops read nothing a frame provides: no stored value, no render
        // size, no state.
        let no_values = ValueStore::default();
        let no_tables = AuthoredTables::default();
        // Its slow ops' jobs run on the instantiating thread.
        let table = JobTable::default();
        let jobs = PullJobs::new(&table, &InlineSpawn, ModeKind::Await);
        // Outside any pull: what it uses and frees is dated now.
        runtime.store().read_clock();
        let mut frame = FrameEncoder::with_new_belt(runtime.gpu().clone(), runtime.store().clone());
        let mut shared = SharedContext {
            gpu: runtime.gpu(),
            values: &no_values,
            frame: &mut frame,
            store: runtime.store(),
            files: runtime.files(),
            tables: &no_tables,
            jobs: &jobs,
            op_samples: None,
        };
        let mut warmed = Vec::new();
        let result = (|| -> Result<()> {
            for (&id, function) in &self.functions {
                let executed = {
                    // Warmed at the entry's path: only the entry's calls are
                    // made where a frame makes them.
                    let makes_calls = id == self.executable.entry();
                    CallPull::new(
                        function,
                        CallPath::entry(),
                        Vec::new(),
                        Arc::new(function.fresh_memory()),
                        StoreAccess::WarmUp,
                        PullScope::Step,
                        function.all_outputs(),
                    )
                    .warm_up(self, makes_calls, state, &mut shared)?;
                    std::mem::take(ignore_poison(state.executed.get_mut()))
                };
                // The function's own: what its calls ran is under their paths.
                warmed.extend(
                    executed
                        .into_iter()
                        .filter(|(path, _)| path.is_entry())
                        .map(|(_, op)| (id, op)),
                );
            }
            Ok(())
        })();
        // Flushed even when a warm-up fails: what it recorded is submitted.
        frame.flush_after(result)?;
        Ok(warmed)
    }

    /// One step of the entry function: the pull of its outputs and its
    /// sinks, which moves the simulation's state (`223-Step and Render.md`).
    pub(crate) fn step_entry(
        &self,
        state: &mut SimulationState,
        arguments: ArgumentProvider<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        let arguments = self.entry_arguments(arguments)?;
        self.pull(StateAccess::Step(state), arguments, shared)
    }

    /// One render of the entry function: reads the simulation's state,
    /// changes nothing a later frame shows. At the size the last step pulled
    /// at, it finds the step's outputs.
    pub(crate) fn render_entry(
        &self,
        state: &SimulationState,
        arguments: ArgumentProvider<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        let arguments = self.entry_arguments(arguments)?;
        self.pull(StateAccess::Render(state), arguments, shared)
    }

    /// The entry function's arguments: for each parameter it reads, what
    /// `arguments` gives for it - by its role for one playing an inherited
    /// role, asked once for all the parts of a role's Bundle, by its name for
    /// another - each part keyed by its content.
    fn entry_arguments(&self, arguments: ArgumentProvider<'_>) -> Result<Vec<CallArgument>> {
        let parameters = &self
            .function(self.executable.entry())?
            .function
            .code
            .parameters;
        let count = parameters.keys().next_back().map_or(0, |last| last + 1);
        let mut call_arguments: Vec<CallArgument> = Vec::with_capacity(count);
        while call_arguments.len() < count {
            let index = call_arguments.len();
            match parameters.get(&index) {
                Some(parameter) => {
                    call_arguments.extend(asked_arguments(parameters, index, parameter, arguments)?)
                }
                // Read by nothing: no key or data is ever asked of it.
                None => call_arguments.push(CallArgument {
                    key: Key::of(&("an unread parameter", index)),
                    data: None,
                    lineage: Lineage::default(),
                }),
            }
        }
        Ok(call_arguments)
    }

    /// One pull of the entry function, called with `arguments`: decides
    /// every op it may run, the calls they plan included, then runs those
    /// whose output is not at hand. A step of an entry whose output half
    /// shows what its step writes is its step half pulled, then its output
    /// half (`FunctionAnalysis::steps_as_halves`).
    pub(crate) fn pull(
        &self,
        mut state: StateAccess<'_>,
        arguments: Vec<CallArgument>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        let function = self.function(self.executable.entry())?;
        let (scope, step_half) = match PullScope::at_entry(state.pull_kind()) {
            PullScope::Step if function.analysis.steps_as_halves => {
                let step_half = self.pull_entry_in(
                    PullScope::StepHalf,
                    state.reborrow(),
                    arguments.clone(),
                    shared,
                )?;
                (PullScope::Render, Some(step_half))
            }
            scope => (scope, None),
        };
        let pulled = self.pull_entry_in(scope, state, arguments, shared)?;
        Ok(match (step_half, pulled) {
            (
                Some(Pulled::Ready {
                    warnings: step_half_warnings,
                    ..
                }),
                Pulled::Ready {
                    outputs,
                    mut warnings,
                },
            ) => {
                warnings.extend(step_half_warnings);
                Pulled::Ready {
                    outputs,
                    warnings: deduplicated(warnings),
                }
            }
            (_, pulled) => pulled,
        })
    }

    /// One pull of the entry function in `scope`.
    fn pull_entry_in(
        &self,
        scope: PullScope,
        mut state: StateAccess<'_>,
        arguments: Vec<CallArgument>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        let function = self.function(self.executable.entry())?;
        let path = CallPath::entry();
        let memory = state.call_memory(&path, function);
        let store_access = match state.pull_kind() {
            PullKind::Step => StoreAccess::Step,
            PullKind::Render => StoreAccess::Render,
        };
        CallPull::new(
            function,
            path,
            arguments,
            memory,
            store_access,
            scope,
            function.all_outputs(),
        )
        .decided(self, state.reborrow(), shared)?
        .run_and_put_back(self, state, shared)
    }
}

/// Loads `id`, after every function it calls: a caller's plan folds in
/// what its callees read.
fn load_function(
    executable: &Executable,
    id: DataFunctionId,
    loaded: &mut HashMap<DataFunctionId, LoadedFunction>,
) -> Result<()> {
    if loaded.contains_key(&id) {
        return Ok(());
    }
    let function = executable.function(id)?.clone();
    for callee in function.code.callees()? {
        load_function(executable, callee, loaded)?;
    }
    let function = LoadedFunction::new(id, function, |callee| {
        loaded
            .get(&callee)
            .internal_context("a callee was loaded after its caller")
    })?;
    loaded.insert(id, function);
    Ok(())
}
/// What `arguments` gives the entry function's `parameter`, at `index` of its `parameters`: one
/// argument, or one per part of the role it plays the first part of.
fn asked_arguments(
    parameters: &BTreeMap<usize, Parameter>,
    index: usize,
    parameter: &Parameter,
    arguments: ArgumentProvider<'_>,
) -> Result<Vec<CallArgument>> {
    let asked = match (parameter.inherited_role(), &parameter.name) {
        (Some(role), _) => EntryParameter::Role(role),
        (None, Some(name)) => EntryParameter::Input(name),
        (None, None) => {
            return Err(internal_error!(
                "the entry function's parameter {index} plays no inherited role and reads no named input, so no driver can give it"
            ));
        }
    };
    let what = match asked {
        EntryParameter::Role(role) => format!("the {role}"),
        EntryParameter::Input(name) => format!("the root's input '{name}'"),
    };
    if parameter.role_part != 0 {
        return Err(internal_error!(
            "the entry function's parameter {index} is part {} of {what}, whose first part it reads at no parameter before it",
            parameter.role_part
        ));
    }
    let parts = arguments(asked).with_context(|| format!("giving {what}"))?;
    let part_count = parts.len();
    let given = (parts.into_iter().enumerate())
        .map(|(part_index, data)| {
            let read = parameters
                .get(&(index + part_index))
                .filter(|read| read.role_part == part_index && read.role == parameter.role)
                .with_internal_context(|| {
                    format!(
                        "{what} given is {part_count} parts, but the entry function reads no part {part_index} of it"
                    )
                })?;
            Ok(CallArgument {
                key: key_of_part(&data, read, part_index, &what)?,
                data: Some(data),
                lineage: Lineage::default(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    // The parameter after the parts given continuing the role is a part not given.
    let parts_missing = part_count == 0
        || parameters
            .get(&(index + part_count))
            .is_some_and(|next| next.role_part != 0);
    if parts_missing {
        return Err(internal_error!(
            "{what} given is {part_count} parts, fewer than the entry function reads"
        ));
    }
    Ok(given)
}

/// The key of `data`, given as part `part_index` of `what` for the parameter `read`, refused
/// when it is not what `read` reads.
fn key_of_part(data: &Data, read: &Parameter, part_index: usize, what: &str) -> Result<Key> {
    match data {
        Data::Value(value) => {
            let given_type = DataType::of_value(value);
            if !given_type.connects_as_is(&read.data_type) {
                return Err(internal_error!(
                    "{what} given is a {given_type} at its part {part_index}, but the entry function reads a {}",
                    read.data_type
                ));
            }
            Ok(Key::of(value))
        }
        // Keyed by its content by its driver (`BufferData::from_cpu_keyed_by_content`).
        Data::Buffer(buffer) => {
            let reads_a_buffer = (read.data_type.as_slot())
                .and_then(SlotType::as_leaf)
                .is_some_and(|leaf| *leaf.form() == Form::List);
            if !reads_a_buffer {
                return Err(internal_error!(
                    "{what} given is a buffer at its part {part_index}, but the entry function reads a {}",
                    read.data_type
                ));
            }
            Ok(buffer.key())
        }
        data => Err(internal_error!(
            "{what} given holds a {data:?} at its part {part_index}, which no driver gives"
        )),
    }
}
