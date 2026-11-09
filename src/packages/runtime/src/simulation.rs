use crate::audio::AudioLease;
use crate::gpu::wgpu_context::DeviceGeneration;
use crate::graph::{LoadedModule, SimulationState};
use crate::jobs::JobHandle;
use crate::prelude::*;
use crate::system_variables::GLOBAL_TIME_SPEED_ID;
use chrono::{Datelike, Timelike};
use std::sync::PoisonError;
use std::time::Duration;
use utils::lock;
use values::prelude::*;
use variables::prelude::*;
use web_time::Instant;

/// The GPU device a simulation was built for was lost since: the module
/// has to be instantiated again, against the recreated device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceLost;

/// A module the `Runtime` runs, with everything that is its own and not the
/// runtime's: the module loaded, its state (its states' past values, each call's
/// last outputs), its clock, the audio it leases, and which GPU device it was
/// built for. Owned by whoever renders it - the preview, an export, a test -
/// which steps it and renders it through the `Runtime`: a step moves it, a
/// render only reads it (`216-Shared Runtime and Simulation.md`,
/// `222-Flat Module.md`, `223-Step and Render.md`).
#[derive(Debug)]
pub struct Simulation {
    pub(crate) loaded: LoadedModule,
    pub(crate) state: SimulationState,
    /// What degrades the last step's output without failing it.
    pub(crate) warnings: Vec<Error>,
    pub(crate) generation: DeviceGeneration,
    /// Held for as long as the module reads audio.
    _audio: Option<AudioLease>,
    /// When the clock was last stepped: what the next step's real delta is
    /// measured from.
    last_step: Option<Instant>,
    /// The last step was `Pending`: the next one finishes it, with the
    /// clocks where they are.
    pub(crate) unfinished_step: bool,
}

impl Simulation {
    /// `state` is the one `loaded`'s warm-up ran for.
    pub(crate) fn new(
        loaded: LoadedModule,
        state: SimulationState,
        generation: DeviceGeneration,
        audio: Option<AudioLease>,
    ) -> Self {
        Self {
            loaded,
            state,
            warnings: Vec::new(),
            generation,
            _audio: audio,
            last_step: None,
            unfinished_step: false,
        }
    }

    /// Holds only the jobs `held`, which a step asked for, dropping the rest.
    pub(crate) fn replace_held_jobs(&mut self, held: HashMap<Key, JobHandle>) {
        *self
            .state
            .jobs
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner) = held;
    }

    /// Holds the jobs a render asked for too, until the next step: an export
    /// awaiting one finds it, and its result, when it renders again.
    pub(crate) fn extend_held_jobs(&self, held: HashMap<Key, JobHandle>) {
        lock(&self.state.jobs).extend(held);
    }

    /// The real time elapsed since the last call, none on the first, and
    /// the measurement restarted: what `Runtime::step` advances the clocks
    /// by.
    pub(crate) fn take_real_delta(&mut self) -> Duration {
        let now = Instant::now();
        let real_delta = self.last_step.map_or(Duration::ZERO, |last| now - last);
        self.last_step = Some(now);
        real_delta
    }

    /// Advances Time by `real_delta`, FrameIndex by one, and Date to the
    /// wall clock: the start of a step.
    pub(crate) fn advance_clocks(
        &mut self,
        variables: &mut dyn VariableStore,
        real_delta: Duration,
    ) -> Result<()> {
        // See `65-Time and FrameIndex Variable Types.md`.
        update_time(variables, real_delta.as_nanos() as i64)?;
        update_frame_index(variables);
        update_date(variables);
        // HACK(Switcher) A scene entered with a reset gets its Time and
        // FrameIndex back to zero, a step late (`OpSwitcher`).
        for switcher in self.state.switchers.values_mut() {
            if let Some(scene) = switcher.reset_pending.take() {
                reset_clocks(variables, &self.loaded.module().variables_of(scene)?);
            }
        }
        // TODO(Runtime) Event
        Ok(())
    }

    /// Takes nothing from a simulation of another device, whose allocations
    /// are gone. Otherwise takes what of `previous` - the simulation this
    /// one replaces, its graph edited and compiled again - still has a place
    /// in this one, not stepped yet: the states of the calls it still makes,
    /// its jobs in flight, and its step count, which keeps counting while
    /// FrameIndex restarts with the variables, which are the caller's
    /// (`229-State Across Recompiles.md`).
    pub fn take_state_from(&mut self, previous: Simulation) -> Result<()> {
        let Simulation {
            loaded,
            state,
            generation,
            ..
        } = previous;
        if generation != self.generation {
            return Ok(());
        }
        self.state
            .carry_over(state, loaded.module(), self.loaded.module())
    }

    /// Starts over on the same module: its states, its step count and its
    /// clock as at instantiation, and a file read with no content hash is
    /// read again, as after a recompile. The jobs it holds go on, for a step
    /// still wanting them. Its variables are the caller's to restart.
    pub fn restart(&mut self) {
        let jobs = std::mem::take(&mut self.state.jobs);
        self.state = SimulationState::new();
        self.state.jobs = jobs;
        self.warnings.clear();
        self.last_step = None;
        self.unfinished_step = false;
    }

    /// What the simulation was instantiated from: what to instantiate again
    /// after a device loss.
    pub fn module(&self) -> &Arc<Module> {
        self.loaded.module()
    }

    /// What degrades the last step's output without failing it: read it
    /// every frame, a warning goes away with its cause.
    pub fn warnings(&self) -> Vec<Error> {
        self.warnings.clone()
    }
}

fn reset_clocks(variables: &mut dyn VariableStore, ids: &[VariableId]) {
    for id in ids {
        let Some(named_variable) = variables.get_mut(id) else {
            continue;
        };
        match &mut named_variable.value {
            ValueWithMetadata::Time(value, _) => value.reset(),
            ValueWithMetadata::FrameIndex(value, _) => value.reset(),
            _ => {}
        }
    }
}

#[instrument(level = "trace", skip_all)]
fn update_time(
    variables: &mut dyn VariableStore,
    real_delta_time_in_nanoseconds: i64,
) -> Result<()> {
    let global_time_speed = match variables.get(VariableIdRef::new(GLOBAL_TIME_SPEED_ID)) {
        Some(NamedVariable {
            value: ValueWithMetadata::Float(value, _),
            ..
        }) => value.0,
        // The app that owns the blackboard must seed it before driving
        // time, so a missing one is that app's bug, not the user's.
        _ => {
            return Err(internal_error!(
                "the global_time_speed system variable is missing or not a Float - register it via register_system_variables before updating variables"
            ));
        }
    };

    variables.for_each_mut(&mut |_, named_variable| {
        if let ValueWithMetadata::Time(value, metadata) = &mut named_variable.value {
            // Skip the first increment so the first frame sees time=0 (ISF spec).
            // Also reset by Switcher on scene change.
            if !value.has_been_updated {
                value.has_been_updated = true;
                return;
            }
            if metadata.is_paused {
                // set_time with same value produces delta_time=0
                let time_in_nanoseconds = value.time_in_nanoseconds_i64();
                value.set_time_in_nanoseconds_i64(time_in_nanoseconds);
                return;
            }
            let speed = metadata.speed * global_time_speed;
            let delta_nanos = match metadata.timestep {
                TimestepMode::Realtime => real_delta_time_in_nanoseconds,
                TimestepMode::Fixed {
                    nanoseconds_per_step,
                } => nanoseconds_per_step,
            };
            let scaled_delta_nanos = (delta_nanos as f64 * speed) as i64;
            value.set_time_in_nanoseconds_i64(value.time_in_nanoseconds_i64() + scaled_delta_nanos);
        }
    });
    Ok(())
}

fn update_frame_index(variables: &mut dyn VariableStore) {
    variables.for_each_mut(&mut |_, named_variable| {
        if let ValueWithMetadata::FrameIndex(value, metadata) = &mut named_variable.value {
            if !value.has_been_updated {
                value.has_been_updated = true;
                return;
            }
            if !metadata.is_paused {
                value.increment();
            }
        }
    });
}

/// Only Date variables with `auto_update` enabled, from the real wall clock -
/// so shaders see the current date even when simulation time is paused.
fn update_date(variables: &mut dyn VariableStore) {
    let now = chrono::Local::now();
    let seconds_in_day =
        now.num_seconds_from_midnight() as f64 + now.nanosecond() as f64 / 1_000_000_000.0;
    let year = now.year() as f64;
    let month = now.month() as f64;
    let day = now.day() as f64;

    variables.for_each_mut(&mut |_, named_variable| {
        if let ValueWithMetadata::Date(value, metadata) = &mut named_variable.value
            && metadata.auto_update
        {
            value.0.x = year;
            value.0.y = month;
            value.0.z = day;
            value.0.w = seconds_in_day;
        }
    });
}
