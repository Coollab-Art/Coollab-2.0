use crate::Clock;
use crate::UiNodePath;
use crate::gpu::wgpu_context::DeviceGeneration;
use crate::graph::{CallingOp, LoadedExecutable, SimulationState};
use crate::jobs::HeldJobs;
use crate::operations::prelude::ShownColumns;
use crate::prelude::*;
use crate::tables::AuthoredTables;
use crate::value_store::ValueStore;
use utils::{ignore_poison, lock};

/// The GPU device a simulation was built for was lost since: the
/// executable has to be instantiated again, against the recreated device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceLost;

/// An executable the `Runtime` runs, with everything that is its own and not the
/// runtime's: the executable loaded, its state (its states' past values, each call's
/// last outputs), the values it reads, the audio it leases, and which GPU
/// device it was built for. Owned by whoever renders it - the preview, an export, a test -
/// which steps it and renders it through the `Runtime`, on its driver's
/// clock (`Clock`), which a recompile keeps: a step moves it, a render only
/// reads it (`216-Shared Runtime and Simulation.md`,
/// `222-Flat Module.md`, `223-Step and Render.md`).
#[derive(Debug)]
pub struct Simulation {
    /// Shared by its forks, as nothing changes it once loaded.
    pub(crate) loaded: Arc<LoadedExecutable>,
    pub(crate) state: SimulationState,
    /// What degrades the last step without failing it: its output, and what
    /// it stepped that no output shows.
    pub(crate) warnings: Vec<Error>,
    pub(crate) generation: DeviceGeneration,
    /// The authored tables its executable reads, which its owner fills and
    /// updates (`OpReadTable`).
    pub(crate) tables: AuthoredTables,
    /// The values its executable reads (`Operand::Stored`), which its owner
    /// writes, and its steps apply.
    pub(crate) values: ValueStore,
    /// The last step was pending (`AwaitedEvaluation::Pending`): the next one finishes it, with
    /// the simulation's step not begun again.
    pub(crate) unfinished_step: bool,
    /// The clock its last step ran on (`Runtime::advance_to`): `None` for one instantiated or
    /// restarted since, which has nothing to render yet.
    pub(crate) stepped_on: Option<Clock>,
}

impl Simulation {
    /// `state` is the one `loaded`'s warm-up ran for; `values` has an entry
    /// for each value its executable reads.
    pub(crate) fn new(
        loaded: LoadedExecutable,
        state: SimulationState,
        values: ValueStore,
        generation: DeviceGeneration,
    ) -> Self {
        Self {
            loaded: Arc::new(loaded),
            state,
            warnings: Vec::new(),
            generation,
            tables: AuthoredTables::new(),
            values,
            unfinished_step: false,
            stepped_on: None,
        }
    }

    /// Holds only the jobs `held`, which a step asked for, dropping the rest.
    pub(crate) fn replace_held_jobs(&mut self, held: HeldJobs) {
        *ignore_poison(self.state.jobs.get_mut()) = held;
    }

    /// Holds the jobs a render asked for too, until the next step: an export
    /// awaiting one finds it, and its result, when it renders again.
    pub(crate) fn extend_held_jobs(&self, held: HeldJobs) {
        lock(&self.state.jobs).extend(held);
    }

    /// Takes the authored tables of `previous`, as they are, and the values
    /// of the entries both read alike (`ValueStore::take_values_from`).
    /// Takes nothing else from a simulation of another device, whose
    /// allocations are gone. Otherwise takes what of `previous` - the simulation this
    /// one replaces, its graph edited and compiled again - still has a place
    /// in this one, not stepped yet: the states of the calls it still makes
    /// and the steps those calls ran, its jobs in flight, its step count, and
    /// the clock its last step ran on. Its clock is its driver's, which a
    /// recompile does not touch (`229-State Across Recompiles.md`).
    pub fn take_state_from(&mut self, previous: Simulation) -> Result<()> {
        let Simulation {
            loaded,
            state,
            generation,
            tables,
            values,
            stepped_on,
            ..
        } = previous;
        self.tables = tables;
        self.values.take_values_from(values);
        if generation != self.generation {
            return Ok(());
        }
        self.stepped_on = stepped_on;
        self.state
            .carry_over(state, loaded.executable(), self.loaded.executable())
    }

    /// A copy of this simulation as its last step left it, which steps and
    /// renders apart from it: what an export renders, so that the frame it
    /// awaits stays the one asked for while the original steps on. Cheap: the
    /// executable and the states' data are shared, copied on a write
    /// (`225-Ownership and In-Place Writes.md`). Starts fresh what cannot be
    /// shared: what its ops keep between frames (a video decoder's cursor,
    /// found again from its time) and its audio lease, the original's keeping
    /// the input open. Holds the jobs the original holds.
    pub fn fork(&self) -> Simulation {
        Simulation {
            loaded: Arc::clone(&self.loaded),
            state: self.state.fork(),
            warnings: self.warnings.clone(),
            generation: self.generation,
            tables: self.tables.clone(),
            values: self.values.clone(),
            unfinished_step: self.unfinished_step,
            stepped_on: self.stepped_on,
        }
    }

    /// Starts over on the same executable: its states and its step count as at
    /// instantiation, never stepped. The jobs it holds go on, for a step still wanting them,
    /// and so do its tables and its values. Its clock is the caller's to
    /// restart.
    pub fn restart(&mut self) {
        let jobs = std::mem::take(&mut self.state.jobs);
        self.state = SimulationState::new();
        self.state.jobs = jobs;
        self.warnings.clear();
        self.unfinished_step = false;
        self.stepped_on = None;
    }

    /// What the simulation was instantiated from: what to instantiate again
    /// after a device loss.
    pub fn executable(&self) -> &Arc<Executable> {
        self.loaded.executable()
    }

    /// What degrades the last step without failing it - its output, and
    /// what it stepped that no output shows, a call's substeps - each located
    /// on the calls it crossed: read it every frame, a warning goes away
    /// with its cause.
    pub fn warnings(&self) -> Vec<Error> {
        self.warnings.clone()
    }

    /// The run each of its states is in, sorted: a readout of whether an
    /// edit seeded them again (`275-State Seeds.md`), equal across a
    /// recompile that kept them.
    pub fn state_runs(&self) -> Vec<Key> {
        self.state.states.runs()
    }

    /// The authored tables its executable reads.
    pub fn tables(&self) -> &AuthoredTables {
        &self.tables
    }

    /// The authored tables its executable reads: what its owner updates when
    /// one changes, never every frame.
    pub fn tables_mut(&mut self) -> &mut AuthoredTables {
        &mut self.tables
    }

    /// The values its executable reads, as its last step read them.
    pub fn values(&self) -> &ValueStore {
        &self.values
    }

    /// Where its owner writes the values its executable reads
    /// (`ValueStore::set`), which its next step applies.
    pub fn values_mut(&mut self) -> &mut ValueStore {
        &mut self.values
    }

    /// The clock its last step ran on: `None` for one instantiated or restarted since. A
    /// recompile keeps it (`take_state_from`).
    pub fn stepped_on(&self) -> Option<Clock> {
        self.stepped_on
    }

    /// What each switcher a UiNode placed shows after the last step, by the UiNode placing it:
    /// listed once per call reaching it, so a scene placed twice lists its switchers twice.
    /// Sorted by the UiNode; the calls of one UiNode in an order that means nothing, but the
    /// same from one frame to the next.
    pub fn switchers_shown(&self) -> impl Iterator<Item = (&UiNodePath, ShownColumns)> {
        let mut shown: Vec<_> = (self.state.switchers.iter())
            .filter_map(|((path, calling_op), state)| match calling_op {
                CallingOp::Placed(site) => Some((site, path, state.shown())),
                CallingOp::Unplaced(_) => None,
            })
            .collect();
        shown.sort_by(|(site, path, _), (other_site, other_path, _)| {
            (site, path).cmp(&(other_site, other_path))
        });
        shown.into_iter().map(|(site, _, shown)| (site, shown))
    }
}
