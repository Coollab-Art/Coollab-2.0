use super::loaded_function::{LoadedFunction, WantedOutputs};
use crate::gpu::cache_store::KeyAsked;
use crate::jobs::JobHandle;
use crate::operations::{CallRate, ClipClock, DataFunctionId, SwitcherState, TickSchedule};
use crate::prelude::*;
use crate::{AuthoredId, UiNodePath};
use std::any::Any;
use std::collections::HashSet;
use std::sync::Mutex;
use utils::{ignore_poison, lock, stable_hash};

/// Where a call is: the route of calls from the entry function that led to
/// it. What a call's state is kept under, so the same function called from
/// two places keeps two states, and what a recompile finds the call again
/// by, walking its route through the new executable. Compared and hashed by the
/// whole route's hash, computed once (`229-State Across Recompiles.md`).
#[derive(Clone)]
pub struct CallPath {
    key: Key,
    /// `None` at the entry.
    last: Option<Arc<CallLink>>,
    /// [`Self::placement`].
    placement: i64,
}

/// What a driver gives the entry function's parameter playing `InheritedRole::Placement`: the
/// placement of the route holding no placed call (`CallPath::placement`).
pub const ENTRY_PLACEMENT: i64 = 0;

/// The last call of a route: one link of it.
#[derive(Debug)]
pub(crate) struct CallLink {
    pub caller: CallPath,
    pub calling_op: CallingOp,
    pub callee: CallIndex,
}

impl CallPath {
    pub(crate) fn entry() -> Self {
        Self {
            key: Key::of(&"entry"),
            last: None,
            placement: ENTRY_PLACEMENT,
        }
    }

    pub(crate) fn is_entry(&self) -> bool {
        self.last.is_none()
    }

    /// The path of the call `callee` made by `op`, one of the ops of
    /// `function`, which runs at this path.
    pub(crate) fn child(&self, function: &DataFunction, op: OpIndex, callee: CallIndex) -> Self {
        let calling_op = CallingOp::of(function, op);
        let placement = placement_at(self.placement, &calling_op);
        Self {
            key: Key::of(&(self.key, &calling_op, callee)),
            placement,
            last: Some(Arc::new(CallLink {
                caller: self.clone(),
                calling_op,
                callee,
            })),
        }
    }

    /// What the call `callee` made by `op`, one of the ops of `function`,
    /// which runs at this path, runs, and the path of that call.
    pub(crate) fn call_at(
        &self,
        function: &DataFunction,
        op: OpIndex,
        callee: CallIndex,
    ) -> Result<(DataFunctionId, Self)> {
        let function_id = function
            .code
            .callees_of(op)?
            .function_at(callee)
            .with_internal_context(|| format!("the op makes no call {callee:?}"))?;
        Ok((function_id, self.child(function, op, callee)))
    }

    /// Which placement of its callee the call is (`InheritedRole::Placement`): a hash of the
    /// UiNodes that placed the calls of its route, in order - never of an op's index, so a
    /// recompile that keeps those UiNodes keeps it, and every session finds it again, the UiNodes'
    /// ids being saved. [`ENTRY_PLACEMENT`] on a route no UiNode placed a call of
    /// (`280-Particle Random Draws.md`).
    pub fn placement(&self) -> i64 {
        self.placement
    }

    /// `None` at the entry.
    pub(crate) fn last_link(&self) -> Option<&CallLink> {
        self.last.as_deref()
    }

    /// Whether it is `call` or a call made under it.
    pub(crate) fn is_within(&self, call: &CallPath) -> bool {
        self == call || self.callers().any(|caller| caller == call)
    }

    /// The calls this one is made under, from its caller to the entry.
    fn callers(&self) -> impl Iterator<Item = &CallPath> {
        std::iter::successors(self.last_link().map(|link| &link.caller), |path| {
            path.last_link().map(|link| &link.caller)
        })
    }

    /// The UiNode that placed the outermost placed call on this route: the
    /// UiNode the route's work counts against. `None` when no UiNode placed any
    /// call on it.
    pub fn outermost_call_site(&self) -> Option<AuthoredId> {
        let mut outermost = None;
        let mut path = self;
        while let Some(link) = path.last_link() {
            if let CallingOp::Placed(site) = &link.calling_op {
                outermost = Some(site.outermost());
            }
            path = &link.caller;
        }
        outermost
    }
}

impl PartialEq for CallPath {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for CallPath {}

/// By the route's hash: an order that means nothing, but the same each run of a build.
impl Ord for CallPath {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key.cmp(&other.key)
    }
}

impl PartialOrd for CallPath {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl std::hash::Hash for CallPath {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.key.hash(hasher);
    }
}

/// The route, from the entry.
impl std::fmt::Debug for CallPath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut links = Vec::new();
        let mut path = self;
        while let Some(link) = path.last_link() {
            links.push((&link.calling_op, link.callee));
            path = &link.caller;
        }
        links.reverse();
        formatter.debug_list().entries(links).finish()
    }
}

/// How an op making calls is found again in a function: by the site of the call a UiNode placed
/// (stable across a recompile), else by its index (a state read).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum CallingOp {
    Placed(UiNodePath),
    Unplaced(OpIndex),
}

/// The placement of a call `calling_op` makes for a caller of placement `caller`: a call a UiNode
/// placed moves it, one it did not keeps the caller's.
fn placement_at(caller: i64, calling_op: &CallingOp) -> i64 {
    match calling_op {
        CallingOp::Placed(site) => {
            let hash = stable_hash(&format!("{caller}/{site}"));
            i64::from_ne_bytes(hash.to_ne_bytes())
        }
        CallingOp::Unplaced(_) => caller,
    }
}

impl CallingOp {
    /// How `op`, one of `function`'s ops, is found again.
    pub(crate) fn of(function: &DataFunction, op: OpIndex) -> Self {
        match function
            .code
            .operations
            .get(op.0)
            .and_then(Operation::call_site)
        {
            Some(site) => Self::Placed(site.clone()),
            None => Self::Unplaced(op),
        }
    }

    /// The op of `function` it is, if it still has one.
    pub(crate) fn op_in(&self, function: &DataFunction) -> Option<OpIndex> {
        match self {
            CallingOp::Placed(site) => function
                .code
                .operations
                .iter()
                .position(|operation| operation.call_site() == Some(site))
                .map(OpIndex),
            // An op a UiNode placed is found by its call site: an index now
            // holding one is not this op.
            CallingOp::Unplaced(op) => (op.0 < function.code.operations.len()
                && Self::of(function, *op) == *self)
                .then_some(*op),
        }
    }
}

/// What a simulation keeps between pulls. A step changes it - each call's
/// roots' last outputs and keys, the states' histories, the switchers'
/// selection - and a render only reads it; what a render may still change,
/// behind a lock, changes nothing it shows: what its ops keep between
/// frames (a video decoder's cursor), what it read, what ran, what its
/// calls keep for the next render.
#[derive(Debug)]
pub(crate) struct SimulationState {
    /// How many steps ran: what dates the calls' memories and the store's
    /// asks. A call's state counts its own steps (`call_steps`).
    pub step_count: u64,
    /// How many steps each call ran, the current one included: what its
    /// states' pasts are counted in and what an op reading them keys itself
    /// on, so a render between two steps finds the step's outputs. A call a
    /// step does not pull - a scene the switcher hides - does not step, and
    /// finds its past as it left it (`251-Fixed-Rate Calls.md`).
    pub(super) call_steps: HashMap<CallPath, CallSteps>,
    /// The step a call pulled now steps in: the simulation's, or a step of
    /// the callee of a call at a rate of its own within it. A call counts one
    /// step per generation (`count_step`).
    pub(crate) step_generation: u64,
    /// Hands each generation a fresh id.
    pub(super) generations_begun: u64,
    /// What each call keeps between pulls, of the calls the last step
    /// pulled: what a step no longer pulls - a scene not shown, a state's
    /// seed once written - holds no GPU memory past the next step.
    pub(super) calls: HashMap<CallPath, Arc<CallMemory>>,
    /// What the renders since a call's last step kept of it, its roots' outputs among them: what
    /// the next render starts from, so a frame held on a clock that no step of this simulation
    /// ran - a recompile while paused - runs its ops once, not every frame. Never settled, so a
    /// render decides the call, finding the outputs by their keys. Dropped once a step puts the
    /// call's own back, or begins.
    pub(super) rendered_calls: Mutex<HashMap<CallPath, Arc<CallMemory>>>,
    pub states: StateStore,
    /// What each switcher shows, and the crossfade under way, by the call it runs in and how it
    /// is found there again: its site, the layer placing it, so a recompile keeps it.
    pub(crate) switchers: HashMap<(CallPath, CallingOp), SwitcherState>,
    /// What an op keeps between frames that is no output - a video
    /// decoder's cursor - per call and op.
    pub op_memory: Mutex<HashMap<(CallPath, OpIndex), Box<dyn Any + Send>>>,
    /// The store entries read or published since the last step began,
    /// renders included: held, so a trim leaves them be
    /// (`223-Step and Render.md`).
    pub(super) working_set: Mutex<HashMap<Key, Arc<KeyedOutputs>>>,
    /// The jobs the last step asked for, and every render since: held, so a
    /// job runs on while the simulation waits on it, and its result stays
    /// for the pull that takes it (`228-Async Ops as Jobs.md`).
    pub(crate) jobs: Mutex<HashMap<Key, JobHandle>>,
    /// The ops that ran since the last step began, calls included.
    // TODO(Runtime) A debug window listing them is the viewer `Debug Option.md`
    // wants for the executor, built the first time someone needs to see it.
    pub(super) executed: Mutex<Vec<(CallPath, OpIndex)>>,
}

impl SimulationState {
    pub fn new() -> Self {
        Self {
            step_count: 0,
            call_steps: HashMap::new(),
            step_generation: 0,
            generations_begun: 0,
            calls: HashMap::new(),
            rendered_calls: Mutex::default(),
            states: StateStore::default(),
            switchers: HashMap::new(),
            op_memory: Mutex::default(),
            working_set: Mutex::default(),
            jobs: Mutex::default(),
            executed: Mutex::default(),
        }
    }

    /// `Simulation::fork`'s copy: everything shared, but what its ops keep
    /// between frames and the ops that ran, which start empty.
    pub(crate) fn fork(&self) -> Self {
        let Self {
            step_count,
            call_steps,
            step_generation,
            generations_begun,
            calls,
            rendered_calls: _,
            states,
            switchers,
            op_memory: _,
            working_set,
            jobs,
            executed: _,
        } = self;
        Self {
            step_count: *step_count,
            call_steps: call_steps.clone(),
            step_generation: *step_generation,
            generations_begun: *generations_begun,
            calls: calls.clone(),
            rendered_calls: Mutex::default(),
            states: states.clone(),
            switchers: switchers.clone(),
            op_memory: Mutex::default(),
            working_set: Mutex::new(lock(working_set).clone()),
            jobs: Mutex::new(lock(jobs).clone()),
            executed: Mutex::default(),
        }
    }

    /// The ops of the entry function that ran since the last step began.
    #[cfg(test)]
    pub fn executed_ops(&self) -> Vec<OpIndex> {
        lock(&self.executed)
            .iter()
            .filter(|(path, _)| path.is_entry())
            .map(|(_, op)| *op)
            .collect()
    }

    /// Begins a step: what ran and what was used are the step's from now,
    /// and the calls the last step did not pull are forgotten - but those
    /// under a call it reused without deciding, which visited none of them.
    /// Not when a step finishes one that was pending: that is the same step.
    pub(crate) fn begin_step(&mut self) {
        let last_step = self.step_count;
        let reused: HashSet<CallPath> = self
            .calls
            .iter()
            .filter(|(_, memory)| memory.reused_in_step == Some(last_step))
            .map(|(path, _)| path.clone())
            .collect();
        self.calls.retain(|path, memory| {
            memory.pulled_in_step == last_step
                || (!reused.is_empty() && path.callers().any(|caller| reused.contains(caller)))
        });
        self.step_count += 1;
        self.step_generation = self.begin_generation();
        ignore_poison(self.rendered_calls.get_mut()).clear();
        ignore_poison(self.executed.get_mut()).clear();
        ignore_poison(self.working_set.get_mut()).clear();
    }

    /// Counts a step of the call at `path`, once per generation.
    pub(super) fn count_step(&mut self, path: &CallPath) {
        let steps = self.call_steps.entry(path.clone()).or_default();
        if steps.counted.first_in(self.step_generation) {
            steps.count += 1;
        }
    }

    /// Enters a step of the callee of a call at a rate of its own - a tick
    /// or a substep - in which what it pulls steps again: the generation to
    /// exit it to (`exit_callee_step`).
    pub(super) fn enter_callee_step(&mut self) -> u64 {
        let callee_step = self.begin_generation();
        std::mem::replace(&mut self.step_generation, callee_step)
    }

    /// Exits a step of a callee, back to the generation `enter_callee_step`
    /// gave.
    pub(super) fn exit_callee_step(&mut self, outer: u64) {
        self.step_generation = outer;
    }

    fn begin_generation(&mut self) -> u64 {
        self.generations_begun += 1;
        self.generations_begun
    }

    /// When the callee at `path`, stepped at a fixed rate, ticks next.
    pub(crate) fn tick_schedule_of(&self, path: &CallPath) -> Option<TickSchedule> {
        match self.call_steps.get(path)?.rate_state? {
            RateState::Ticks(schedule) => Some(schedule),
            RateState::Substeps(_) => None,
        }
    }

    pub(crate) fn set_tick_schedule(&mut self, path: CallPath, schedule: TickSchedule) {
        self.call_steps.entry(path).or_default().rate_state = Some(RateState::Ticks(schedule));
    }

    /// Whether the current generation is the first to run the substeps of
    /// the callee at `path`, stepped at a minimum rate, which it then has
    /// (`272-Substepped Calls.md`).
    pub(crate) fn first_to_substep(&mut self, path: CallPath) -> bool {
        let generation = self.step_generation;
        let steps = self.call_steps.entry(path).or_default();
        let mut substepped = match steps.rate_state {
            Some(RateState::Substeps(substepped)) => substepped,
            Some(RateState::Ticks(_)) | None => OncePerGeneration::default(),
        };
        let first = substepped.first_in(generation);
        steps.rate_state = Some(RateState::Substeps(substepped));
        first
    }

    /// Starts the call at `path`, and every call under it, over as if freshly placed: their states
    /// seeded again as a new run, which reads back nothing cached of the old one; what they keep
    /// between pulls and what their ops keep between frames forgotten; and the switchers among
    /// them showing what they select at once, their clips' clocks unstarted. The steps they
    /// counted stay, never going back (`Clock::step_index`).
    pub(crate) fn restart_call(&mut self, path: &CallPath) {
        // Every field named, so one added later is a compile error here until it says whether a
        // restart forgets it. The per-call fields are kept apart rather than in one struct per
        // call: each has its own lifetime (pruned each step, cleared each step, empty in a fork)
        // and its own lock, which a struct would only move into per-field rules of its own.
        let Self {
            step_count: _,
            call_steps,
            step_generation: _,
            generations_begun: _,
            calls,
            rendered_calls,
            states,
            switchers,
            op_memory,
            working_set: _,
            jobs: _,
            executed: _,
        } = self;
        states.forget_calls_within(path);
        for (_, steps) in (call_steps.iter_mut()).filter(|(call, _)| call.is_within(path)) {
            *steps = CallSteps {
                count: steps.count,
                counted: steps.counted,
                ..CallSteps::default()
            };
        }
        calls.retain(|call, _| !call.is_within(path));
        (ignore_poison(rendered_calls.get_mut())).retain(|call, _| !call.is_within(path));
        switchers.retain(|(call, _), _| !call.is_within(path));
        (ignore_poison(op_memory.get_mut())).retain(|(call, _), _| !call.is_within(path));
    }

    /// The clock of the clip at `path`, `None` before it is first shown.
    pub(crate) fn clip_clock_of(&self, path: &CallPath) -> Option<ClipClock> {
        self.call_steps.get(path)?.clip_clock
    }

    pub(crate) fn set_clip_clock(&mut self, path: CallPath, clock: ClipClock) {
        self.call_steps.entry(path).or_default().clip_clock = Some(clock);
    }

    /// How many steps the call at `path` ran, the current one included.
    pub(crate) fn steps_of(&self, path: &CallPath) -> u64 {
        self.call_steps.get(path).map_or(0, |steps| steps.count)
    }

    fn keep_in_working_set(&self, entry: Arc<KeyedOutputs>) {
        lock(&self.working_set).insert(entry.key, entry);
    }

    /// What `store` keeps under `key`, which this simulation then holds
    /// until its next step.
    pub(super) fn find_in(&self, store: &CacheStore, key: Key) -> Option<Arc<KeyedOutputs>> {
        let found = store.get(key)?;
        self.keep_in_working_set(found.clone());
        Some(found)
    }

    /// `find_in`, recording that `key` was asked for
    /// (`CacheStore::get_and_record_ask`).
    pub(super) fn find_and_record_ask_in(
        &self,
        store: &CacheStore,
        key: Key,
    ) -> (Option<Arc<KeyedOutputs>>, KeyAsked) {
        let (found, asked) = store.get_and_record_ask(key);
        if let Some(found) = &found {
            self.keep_in_working_set(found.clone());
        }
        (found, asked)
    }

    /// Publishes `outputs` once `frame` is submitted, which this simulation
    /// holds until its next step.
    pub(super) fn publish(
        &self,
        frame: &mut FrameEncoder,
        outputs: Arc<KeyedOutputs>,
        retention: Retention,
    ) {
        self.keep_in_working_set(outputs.clone());
        frame.publish_on_submit(outputs, retention);
    }

    /// Puts back what a step's pull of the call at `path` kept, which it
    /// pulled.
    pub(super) fn put_back_call_memory(&mut self, path: CallPath, mut memory: Arc<CallMemory>) {
        Arc::make_mut(&mut memory).pulled_in_step = self.step_count;
        ignore_poison(self.rendered_calls.get_mut()).remove(&path);
        self.calls.insert(path, memory);
    }

    /// Keeps what a render's pull of the call at `path` kept, when it changed what it started
    /// from (`rendered_calls`).
    pub(super) fn keep_rendered_call_memory(&self, path: CallPath, mut memory: Arc<CallMemory>) {
        let mut rendered = lock(&self.rendered_calls);
        let started_from = rendered.get(&path).or_else(|| self.calls.get(&path));
        if started_from.is_some_and(|started_from| Arc::ptr_eq(started_from, &memory)) {
            return;
        }
        Arc::make_mut(&mut memory).settled = false;
        rendered.insert(path, memory);
    }
}

/// Whether a pull is a step, which may change the simulation's state, or a
/// render, which only reads it (`223-Step and Render.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, strum::IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum PullKind {
    Step,
    Render,
}

/// The steps one call ran (`SimulationState::call_steps`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CallSteps {
    pub count: u64,
    counted: OncePerGeneration,
    /// What it keeps between frames, stepped at a rate of its own.
    rate_state: Option<RateState>,
    /// Its clock, as a clip of a switcher: where its time is, which a switcher derives from the
    /// clock it receives (`WhileHidden`).
    pub(crate) clip_clock: Option<ClipClock>,
}

impl CallSteps {
    /// What a recompile keeps of them, the call now stepped at `rate` (`None`
    /// for a call no `OpCall` makes): its count, and what its rate keeps
    /// where its call is still at that rate. What only a generation of the
    /// previous simulation meant is dropped.
    pub(super) fn carried_over(&self, rate: Option<&CallRate>) -> Self {
        let rate_state = match (self.rate_state, rate) {
            (Some(RateState::Ticks(schedule)), Some(CallRate::Fixed(_))) => {
                Some(RateState::Ticks(schedule))
            }
            (Some(RateState::Ticks(_) | RateState::Substeps(_)) | None, _) => None,
        };
        Self {
            count: self.count,
            rate_state,
            clip_clock: self.clip_clock,
            ..Self::default()
        }
    }
}

/// What a call at a rate of its own keeps between frames, of its mode.
#[derive(Debug, Clone, Copy)]
enum RateState {
    /// At a fixed rate (`FixedRate`): when it ticks next.
    Ticks(TickSchedule),
    /// At a minimum rate (`MinRate`): the generation that ran its last
    /// substeps.
    Substeps(OncePerGeneration),
}

/// What happens once per generation (`SimulationState::step_generation`): a
/// step resumed after a pending job is the same generation, and must not do
/// it again.
#[derive(Debug, Clone, Copy, Default)]
struct OncePerGeneration {
    last: Option<u64>,
}

impl OncePerGeneration {
    /// Whether `generation` is the first to ask, which it then is.
    fn first_in(&mut self, generation: u64) -> bool {
        let first = self.last != Some(generation);
        self.last = Some(generation);
        first
    }
}

/// The simulation's state as a pull reaches it: a step changes it, a render
/// only reads it - which is what makes a render pure, and an export between
/// two frames leave the next one as it would have been.
pub(crate) enum StateAccess<'a> {
    Step(&'a mut SimulationState),
    Render(&'a SimulationState),
}

impl StateAccess<'_> {
    /// What the call at `path`, running `function`, kept: taken from the
    /// simulation by a step, which puts it back
    /// (`SimulationState::put_back_call_memory`); shared with it by a
    /// render, whose first write copies it, which the renders after it
    /// start from (`SimulationState::rendered_calls`). A fresh memory when
    /// it kept nothing.
    pub(super) fn call_memory(
        &mut self,
        path: &CallPath,
        function: &LoadedFunction,
    ) -> Arc<CallMemory> {
        let kept = match self {
            StateAccess::Step(state) => state.calls.remove(path),
            StateAccess::Render(state) => lock(&state.rendered_calls)
                .get(path)
                .or_else(|| state.calls.get(path))
                .cloned(),
        };
        kept.unwrap_or_else(|| Arc::new(function.fresh_memory()))
    }

    pub fn read(&self) -> &SimulationState {
        match self {
            StateAccess::Step(state) => state,
            StateAccess::Render(state) => state,
        }
    }

    /// The state, to change: a step's only, an error in a render.
    pub fn changeable(&mut self) -> Result<&mut SimulationState> {
        match self {
            StateAccess::Step(state) => Ok(state),
            StateAccess::Render(_) => Err(internal_error!(
                "a render tried to change the simulation, which only a step does"
            )),
        }
    }

    pub fn pull_kind(&self) -> PullKind {
        match self {
            StateAccess::Step(_) => PullKind::Step,
            StateAccess::Render(_) => PullKind::Render,
        }
    }

    pub fn reborrow(&mut self) -> StateAccess<'_> {
        match self {
            StateAccess::Step(state) => StateAccess::Step(state),
            StateAccess::Render(state) => StateAccess::Render(state),
        }
    }
}

/// What a call keeps between pulls, written by a step: a render starts from
/// a copy, kept for the renders until the next step.
#[derive(Debug, Clone)]
pub(super) struct CallMemory {
    /// The last outputs of the outputs' ops and of the sinks. An output op's
    /// is what the call returns; a sink's proves its effect - writing this
    /// simulation's state - happened under its key, which a store entry,
    /// written by any simulation, cannot.
    pub(super) root_outputs: Vec<Option<Arc<KeyedOutputs>>>,
    /// The lineage each op had when its root output was kept: what may
    /// stand in for it while that lineage stays (`CallPull::stand_in`).
    pub(super) root_output_lineages: Vec<Lineage>,
    /// The key each op last had an output of its own under: what a `Live`
    /// pull finds in the store to show for the op while it is pending
    /// (`228-Async Ops as Jobs.md`). A key, not the outputs: the store
    /// decides what is kept, within its budget.
    pub(super) last_output_keys: Vec<Option<KeyInLineage>>,
    /// By job op, the key of the last job it started, and of the last one a
    /// pull found done: what a `Live` pull shows for the op while its next
    /// job runs, though no pull asks for their keys any more (a readback's
    /// moves every step). Looked up in the job table, which keeps a job's
    /// result while a pull holds it, every pull looking it up holding it.
    pub(super) last_started_jobs: Vec<Option<KeyInLineage>>,
    pub(super) last_done_jobs: Vec<Option<KeyInLineage>>,
    /// By op making calls, the lineage of each part of its plan as last
    /// decided: what its plan read itself (a read's state), then each of its
    /// calls. What its lineage takes for a part a pull leaves undecided, its
    /// plan not made or a call waiting on an earlier one
    /// (`CallPull::settle_plan_lineage`).
    pub(super) plan_lineages: Vec<Vec<Lineage>>,
    /// The `step_count` of the last step that pulled the call.
    pub(super) pulled_in_step: u64,
    /// The `step_count` of the last step that reused it without deciding:
    /// the memories of the calls under it stay (`begin_step`).
    pub(super) reused_in_step: Option<u64>,
    /// The keys of the leaves the last step decided the call under
    /// (`CallPull::read_leaf_keys`): what tells a pull which moved since.
    pub(super) leaf_keys: Option<Vec<Key>>,
    /// That decision settled (`CallPull::record_step`): a pull none of
    /// whose leaves moved returns the call's output from here, deciding
    /// nothing.
    pub(super) settled: bool,
    /// The outputs that decision computed: a pull wanting another one decides
    /// the call.
    pub(super) settled_outputs: WantedOutputs,
    /// By op, the key the last step gave it when current: what an op may
    /// keep, and what its readers check their operands against
    /// (`CallPull::kept_key`). Unlike `last_output_keys`, forgotten as soon
    /// as a step leaves the op not current.
    pub(super) keys_in_last_step: Vec<Option<Key>>,
}

impl CallMemory {
    /// One of a function of `op_count` ops, which kept nothing yet.
    pub(super) fn new(op_count: usize) -> Self {
        Self {
            root_outputs: vec![None; op_count],
            root_output_lineages: vec![Lineage::default(); op_count],
            last_output_keys: vec![None; op_count],
            last_started_jobs: vec![None; op_count],
            last_done_jobs: vec![None; op_count],
            plan_lineages: vec![Vec::new(); op_count],
            pulled_in_step: 0,
            reused_in_step: None,
            leaf_keys: None,
            settled: false,
            settled_outputs: WantedOutputs::none(),
            keys_in_last_step: vec![None; op_count],
        }
    }
}

/// A key an op had, and the lineage it had then: what stands in for the op
/// while that lineage stays (`CallPull::stand_in`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct KeyInLineage {
    pub key: Key,
    pub lineage: Lineage,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two UiNodes placing one scene give two placements, nested placements tell their routes
    /// apart, and a call no UiNode placed keeps its caller's.
    #[test]
    fn a_placement_moves_with_each_placed_call_only() {
        let placed = |caller, counter| {
            let site = UiNodePath::of_ui_node(AuthoredId::new(0, counter));
            placement_at(caller, &CallingOp::Placed(site))
        };
        let (one, two) = (placed(ENTRY_PLACEMENT, 1), placed(ENTRY_PLACEMENT, 2));
        assert_ne!(one, two);
        assert_ne!(placed(one, 3), placed(two, 3));
        assert_eq!(placement_at(one, &CallingOp::Unplaced(OpIndex(4))), one);
    }

    /// Pinned: a saved project's particles draw the same numbers in every version.
    #[test]
    fn a_placement_is_stable() {
        assert_eq!(
            placement_at(
                ENTRY_PLACEMENT,
                &CallingOp::Placed(UiNodePath::of_ui_node(AuthoredId::new(0x1f, 3)))
            ),
            6_167_109_688_301_661_764
        );
    }
}
