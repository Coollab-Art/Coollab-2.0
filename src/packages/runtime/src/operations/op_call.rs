use crate::NodeId;
use crate::clock::Clock;
use crate::jobs::ModeKind;
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::{DurationValue, FrequencyValue, NormalizedValue, TimePointValue, Value};
use slots::{ClockRole, InheritedRole, Role};
use std::num::NonZeroU32;
use std::time::Duration;

/// Calls `function` with its arguments, each read from a pin: a scene placed
/// in a graph, whose code is a function of the module rather than pasted into
/// its caller. Its outputs are the callee's, which the callee keeps: a call
/// is never published itself (`FunctionAnalysis`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpCall {
    pub label: Option<String>,
    pub function: FunctionId,
    /// One per parameter of `function`, in its order.
    pub arguments: Vec<UntypedInputPin>,
    /// The UiNode that placed it, if one did: what its callee's state is kept
    /// under. Part of the function holding it, so two scenes of identical
    /// code placing calls by two different UiNodes stay two functions, but not
    /// of its configuration's key (`229-State Across Recompiles.md`).
    pub placed_by: Option<NodeId>,
    /// How often it steps its callee.
    #[input_pins]
    pub rate: CallRate,
}

/// How often a call steps its callee, each rate read from a pin when the
/// call is planned, so a scene input can drive it (`251-Fixed-Rate Calls.md`,
/// `272-Substepped Calls.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub enum CallRate {
    /// Once per step of its caller.
    EveryFrame,
    /// Once per step of its caller, in substeps of at most one over a rate.
    AtLeast(#[input_pins] Substeps),
    Fixed(#[input_pins] FixedRate),
}

/// A fixed rate a call ticks its callee at, on its caller's clock: what a
/// [`FixedRate`] reads from its pin, each frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TickRate {
    /// Between two ticks: one over the rate. Never zero.
    period: Duration,
    /// How many ticks a live frame runs at most, falling behind past it -
    /// time slows - rather than taking ever longer; `None` runs every tick
    /// due. Every tick due runs when awaited (exports, tests).
    max_ticks_per_frame: Option<NonZeroU32>,
}

impl TickRate {
    pub fn new(period: Duration, max_ticks_per_frame: Option<NonZeroU32>) -> Result<Self> {
        if period.is_zero() {
            return Err(internal_error!("a fixed rate ticks a period of zero apart"));
        }
        Ok(Self {
            period,
            max_ticks_per_frame,
        })
    }

    /// `rate` ticks per second.
    pub fn of_rate(
        FrequencyValue(rate_in_hertz): FrequencyValue,
        max_ticks_per_frame: Option<NonZeroU32>,
    ) -> Result<Self> {
        let period = Duration::try_from_secs_f64(1.0 / verified_rate(rate_in_hertz)?)
            .ok()
            .filter(|period| !period.is_zero())
            .with_context(|| format!("an update rate of {rate_in_hertz} Hz is not supported"))
            .fix("give another rate")?;
        Self::new(period, max_ticks_per_frame)
    }

    pub fn period(&self) -> Duration {
        self.period
    }

    fn period_in_nanoseconds(&self) -> i64 {
        DurationValue::from_duration(self.period).0
    }

    /// The ticks due by `now_in_nanoseconds`, each its clock, and the
    /// schedule after them: the first one at `now_in_nanoseconds` when there
    /// is none yet, or after a jump. Live, past `max_ticks_per_frame`, the
    /// ticks still due are dropped: the call falls behind.
    fn ticks_due(
        &self,
        schedule: Option<TickSchedule>,
        now_in_nanoseconds: i64,
        jumped: bool,
        mode: ModeKind,
    ) -> (Vec<Clock>, TickSchedule) {
        let max_ticks = match mode {
            ModeKind::Live => self.max_ticks_per_frame,
            ModeKind::Await => None,
        };
        let period_in_nanoseconds = self.period_in_nanoseconds();
        let frame_rate_in_hertz = 1.0 / self.period.as_secs_f64();
        let mut schedule = match schedule {
            Some(schedule) if !jumped => schedule,
            _ => TickSchedule {
                next_tick_in_nanoseconds: now_in_nanoseconds,
                next_frame_index: 0,
            },
        };
        let mut due = Vec::new();
        while schedule.next_tick_in_nanoseconds <= now_in_nanoseconds
            && max_ticks.is_none_or(|max_ticks| due.len() < max_ticks.get() as usize)
        {
            let first = schedule.next_frame_index == 0;
            due.push(Clock {
                current_time_in_nanoseconds: schedule.next_tick_in_nanoseconds,
                frame_delta: if first { Duration::ZERO } else { self.period },
                frame_index: schedule.next_frame_index,
                frame_rate_in_hertz,
                time_jump: jumped && due.is_empty(),
            });
            schedule.next_tick_in_nanoseconds += period_in_nanoseconds;
            schedule.next_frame_index += 1;
        }
        // The ticks dropped: the next one falls now, already due, and the
        // frame shows the last one fully advanced.
        if schedule.next_tick_in_nanoseconds <= now_in_nanoseconds {
            schedule.next_tick_in_nanoseconds = now_in_nanoseconds;
        }
        (due, schedule)
    }

    /// How far between its last tick and its next one `now_in_nanoseconds`
    /// falls, in [0, 1]: fully advanced before any tick.
    fn tick_progress(&self, schedule: Option<TickSchedule>, now_in_nanoseconds: i64) -> f64 {
        let Some(schedule) = schedule else {
            return Clock::FULLY_ADVANCED_TICK_PROGRESS.0;
        };
        let period_in_nanoseconds = self.period_in_nanoseconds();
        let last_tick = schedule.next_tick_in_nanoseconds - period_in_nanoseconds;
        ((now_in_nanoseconds - last_tick) as f64 / period_in_nanoseconds as f64).clamp(0.0, 1.0)
    }
}

/// The least rate a call substeps its callee at, every frame: what a
/// [`Substeps`] reads from its pin, each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinRate {
    rate_in_hertz: f64,
}

impl MinRate {
    pub fn new(FrequencyValue(rate_in_hertz): FrequencyValue) -> Result<Self> {
        Ok(Self {
            rate_in_hertz: verified_rate(rate_in_hertz)?,
        })
    }

    /// The substeps `frame` is cut into, each its clock: as few as keep each
    /// at most one over the rate long, at least one, in equal parts of its
    /// delta, each at the time its part ends - the last at the frame's. Their
    /// index counts on from `first_index`, the frame's own unread; the first
    /// carries the frame's jump. A frame of no delta - frame 0, a pause - is
    /// one substep of none (`272-Substepped Calls.md`).
    fn substeps(&self, frame: &Clock, first_index: i64) -> Vec<Clock> {
        let delta_in_nanoseconds = DurationValue::from_duration(frame.frame_delta).0;
        // A delta rounded to whole nanoseconds - a 60th of a second - must
        // not add a substep: the nanosecond rounding may have added is cut.
        let count = (self.rate_in_hertz * (delta_in_nanoseconds - 1) as f64 / 1e9)
            .ceil()
            .max(1.0) as i64;
        let start_in_nanoseconds = frame.current_time_in_nanoseconds - delta_in_nanoseconds;
        let end_of = |part: i64| {
            let elapsed = i128::from(delta_in_nanoseconds) * i128::from(part) / i128::from(count);
            start_in_nanoseconds.saturating_add(i64::try_from(elapsed).unwrap_or(i64::MAX))
        };
        (1..=count)
            .map(|part| {
                let end = end_of(part);
                Clock {
                    current_time_in_nanoseconds: end,
                    frame_delta: Duration::from_nanos(
                        u64::try_from(end - end_of(part - 1)).unwrap_or(0),
                    ),
                    frame_index: first_index + part - 1,
                    frame_rate_in_hertz: frame.frame_rate_in_hertz * count as f64,
                    time_jump: frame.time_jump && part == 1,
                }
            })
            .collect()
    }
}

/// A rate a call reads from its pin, in hertz: a user error at 0, negative
/// or not finite.
fn verified_rate(rate_in_hertz: f64) -> Result<f64> {
    if rate_in_hertz.is_finite() && rate_in_hertz > 0.0 {
        Ok(rate_in_hertz)
    } else {
        Err(
            user_error!("an update rate of {rate_in_hertz} Hz is not supported")
                .fix("give a rate above 0 Hz"),
        )
    }
}

/// A call stepping its callee at a rate of its own: each frame, the ticks
/// due on its caller's clock, each a step of its callee's step half on the
/// tick's clock - given to the callee's parameters playing a part of the
/// clock - then its output on the frame's, with its `tick_progress`
/// (`251-Fixed-Rate Calls.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct FixedRate {
    /// Read each frame (`TickRate::of_rate`).
    pub rate: InputPin<DtyFrequency>,
    /// How many ticks a live frame runs at most (`TickRate`).
    pub max_ticks_per_frame: Option<NonZeroU32>,
    /// The caller's clock, which the ticks are scheduled on.
    pub current_time: InputPin<DtyTimePoint>,
    pub time_jump: InputPin<DtyEvent>,
}

/// A call stepping its callee every frame, in substeps of at most one over
/// its least rate: each frame, as many steps of its callee's step half as
/// that takes, each on its substep's clock (`MinRate::substeps`), then its
/// output on the frame's. Nothing is left over between two frames, so it
/// gives no `tick_progress`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct Substeps {
    /// Read each frame (`MinRate::new`).
    pub min_rate: InputPin<DtyFrequency>,
    /// The caller's clock, which each frame's substeps are cut from.
    pub current_time: InputPin<DtyTimePoint>,
    pub frame_delta: InputPin<DtyDuration>,
    pub frame_rate: InputPin<DtyFrequency>,
    pub time_jump: InputPin<DtyEvent>,
}

/// When a fixed-rate call ticks next, kept with its callee's steps
/// (`CallSteps`), carried over a recompile.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TickSchedule {
    /// When the next tick falls, on the caller's clock.
    next_tick_in_nanoseconds: i64,
    next_frame_index: i64,
}

impl OpCall {
    /// The call of the function it runs, its only one.
    pub(crate) const FUNCTION_CALLEE: CallIndex = CallIndex::Fixed(0);

    /// Not the UiNode placing it: two placements of a scene with the same
    /// arguments compute the same output, and share it
    /// (`224-Scenes as Called Functions.md`).
    fn config_key(&self) -> Key {
        let OpCall {
            label,
            function,
            arguments,
            placed_by: _,
            rate,
        } = self;
        Key::of(&(label, function, arguments, rate))
    }

    /// Its one call, its arguments read from its pins - and at a rate of its
    /// own, in a step, the steps of its callee before it: at a fixed rate, the
    /// ticks due, its output then made on the frame's clock with how far it
    /// falls between two ticks; at a least rate, the frame's substeps, its
    /// output then made on the frame's clock.
    fn plan(&self, ctx: &mut PlanContext<'_>) -> Result<CallPlan> {
        let pins: Vec<PlannedArgument> = (0..self.arguments.len())
            .map(PlannedArgument::Pin)
            .collect();
        let (ticks, output_arguments) = match &self.rate {
            CallRate::EveryFrame => {
                return Ok(CallPlan::calls(
                    Key::of(&()),
                    vec![PlannedCall::whole(Self::FUNCTION_CALLEE, pins)],
                    Some(0),
                ));
            }
            CallRate::AtLeast(substeps) => {
                let ticks = match ctx.pull_kind() {
                    PullKind::Step => self.plan_substeps(substeps, ctx, &pins)?,
                    PullKind::Render => Vec::new(),
                };
                (ticks, pins)
            }
            CallRate::Fixed(fixed_rate) => self.plan_fixed_rate(fixed_rate, ctx, pins)?,
        };
        let output = PlannedCall {
            callee: Self::FUNCTION_CALLEE,
            arguments: output_arguments,
            half: CallHalf::Output,
        };
        let mut plan = CallPlan::calls(Key::of(&()), vec![output], Some(0));
        plan.ticks = ticks;
        Ok(plan)
    }

    /// In a step, the ticks due, which it keeps the schedule of; and its
    /// output's arguments, `pins` but for `tick_progress`.
    fn plan_fixed_rate(
        &self,
        fixed_rate: &FixedRate,
        ctx: &mut PlanContext<'_>,
        pins: Vec<PlannedArgument>,
    ) -> Result<(Vec<PlannedCall>, Vec<PlannedArgument>)> {
        let rate = TickRate::of_rate(
            ctx.resolve(&fixed_rate.rate)?,
            fixed_rate.max_ticks_per_frame,
        )
        .with_context(|| self.rate_context())?;
        let TimePointValue(now_in_nanoseconds) = ctx.resolve(&fixed_rate.current_time)?;
        let (ticks, schedule) = match ctx.pull_kind() {
            PullKind::Step => {
                let jumped = ctx.resolve(&fixed_rate.time_jump)?.triggered();
                let (clocks, next) =
                    rate.ticks_due(ctx.tick_schedule()?, now_in_nanoseconds, jumped, ctx.mode());
                ctx.set_tick_schedule(next)?;
                (tick_calls(ctx, &pins, &clocks)?, Some(next))
            }
            PullKind::Render => (Vec::new(), ctx.tick_schedule()?),
        };
        let progress = Value::Normalized(NormalizedValue(
            rate.tick_progress(schedule, now_in_nanoseconds),
        ));
        let tick_progress_parameters = ctx
            .callee_parameters(Self::FUNCTION_CALLEE)?
            .iter()
            .filter(|(_, parameter)| {
                parameter.role.as_ref().and_then(Role::inherited)
                    == Some(&InheritedRole::TickProgress)
            })
            .map(|(&index, _)| (index, progress.clone()));
        let output_arguments = with_values(&pins, tick_progress_parameters)?;
        Ok((ticks, output_arguments))
    }

    /// The frame's substeps, unless this step already ran them - a step
    /// finishing one that was pending is the same step - which it keeps the
    /// index of.
    fn plan_substeps(
        &self,
        substeps: &Substeps,
        ctx: &mut PlanContext<'_>,
        pins: &[PlannedArgument],
    ) -> Result<Vec<PlannedCall>> {
        let rate =
            MinRate::new(ctx.resolve(&substeps.min_rate)?).with_context(|| self.rate_context())?;
        let Some(first_index) = ctx.substeps_to_run()? else {
            return Ok(Vec::new());
        };
        let DurationValue(delta_in_nanoseconds) = ctx.resolve(&substeps.frame_delta)?;
        let frame_delta = u64::try_from(delta_in_nanoseconds)
            .map(Duration::from_nanos)
            .ok()
            .with_context(|| format!("a frame delta of {delta_in_nanoseconds} ns is negative"))
            .with_context(|| self.rate_context())?;
        let frame = Clock {
            current_time_in_nanoseconds: ctx.resolve(&substeps.current_time)?.0,
            frame_delta,
            // Unread: the substeps count their own.
            frame_index: 0,
            frame_rate_in_hertz: ctx.resolve(&substeps.frame_rate)?.0,
            time_jump: ctx.resolve(&substeps.time_jump)?.triggered(),
        };
        let clocks = rate.substeps(&frame, first_index);
        ctx.ran_substeps(clocks.len())?;
        tick_calls(ctx, pins, &clocks)
    }

    /// What a rate refused is the error of.
    fn rate_context(&self) -> String {
        match &self.label {
            Some(label) => format!("the update rate of '{label}'"),
            None => "the update rate of a scene".to_owned(),
        }
    }
}

/// A call of the callee's step half per clock, giving its parameters playing
/// a part of the clock that clock's.
fn tick_calls(
    ctx: &PlanContext<'_>,
    pins: &[PlannedArgument],
    clocks: &[Clock],
) -> Result<Vec<PlannedCall>> {
    let clock_parameters: Vec<(usize, ClockRole)> = ctx
        .callee_parameters(OpCall::FUNCTION_CALLEE)?
        .iter()
        .filter_map(
            |(&index, parameter)| match parameter.role.as_ref().and_then(Role::inherited) {
                Some(InheritedRole::Clock(role)) => Some((index, *role)),
                _ => None,
            },
        )
        .collect();
    clocks
        .iter()
        .map(|clock| {
            let clock_values = clock_parameters
                .iter()
                .map(|&(index, role)| (index, clock.value_of(role)));
            Ok(PlannedCall {
                callee: OpCall::FUNCTION_CALLEE,
                arguments: with_values(pins, clock_values)?,
                half: CallHalf::Tick,
            })
        })
        .collect()
}

/// `pins`, but for the arguments given `values` by index.
fn with_values(
    pins: &[PlannedArgument],
    values: impl IntoIterator<Item = (usize, Value)>,
) -> Result<Vec<PlannedArgument>> {
    let mut arguments = pins.to_vec();
    for (index, value) in values {
        let argument = arguments
            .get_mut(index)
            .with_internal_context(|| format!("the call has no argument {index}"))?;
        *argument = PlannedArgument::Data(KeyedData::of_value(value));
    }
    Ok(arguments)
}

impl Execute for OpCall {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Ok(ctx.make_output_call()?.into())
    }
}

impl OpTraits for OpCall {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: true,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        config_key: |op, _| Ok(op.config_key()),
        keying: Keying::Plan(Planner {
            callees: |op, _| Ok(Callees::Fixed(vec![op.function])),
            argument_pins: |op| op.arguments.iter().map(|argument| argument.from).collect(),
            forwarded_roles: |_| None,
            // A fixed rate's schedule moves only with its current time and
            // its jump, which key it already, and reaches its output call's
            // key through the tick progress it gives; a least rate's substep
            // index reaches only its ticks, which run in every step.
            reads_state: false,
            plan_changes_state: |op| match op.rate {
                CallRate::EveryFrame => false,
                CallRate::AtLeast(_) | CallRate::Fixed(_) => true,
            },
            plan: |op, ctx| op.plan(ctx),
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two placements of one scene compute one output, but the functions
    /// placing it by two different UiNodes are two functions: each keeps its
    /// calls' states under its own UiNodes.
    #[test]
    fn the_node_placing_a_call_enters_the_function_id_but_not_the_op_key() {
        let mut functions = ModuleBuilder::new();
        let scene = functions.add(Function::default()).unwrap();
        let placed_by = |node| {
            Operation::Call(OpCall {
                label: None,
                function: scene,
                arguments: vec![],
                placed_by: Some(NodeId::new(0, node)),
                rate: CallRate::EveryFrame,
            })
        };
        let any_function = Function::default();
        assert_eq!(
            placed_by(1).config_key(&any_function).unwrap(),
            placed_by(2).config_key(&any_function).unwrap()
        );
        let placing = |node| Function {
            operations: vec![placed_by(node)],
            ..Function::default()
        };
        assert_ne!(
            functions.add(placing(1)).unwrap(),
            functions.add(placing(2)).unwrap()
        );
    }

    const PERIOD_IN_NANOSECONDS: i64 = 100_000_000;

    /// 10 Hz.
    fn ten_hertz() -> TickRate {
        TickRate::new(
            Duration::from_nanos(PERIOD_IN_NANOSECONDS as u64),
            NonZeroU32::new(4),
        )
        .unwrap()
    }

    fn schedule(next_tick_in_nanoseconds: i64, next_frame_index: i64) -> Option<TickSchedule> {
        Some(TickSchedule {
            next_tick_in_nanoseconds,
            next_frame_index,
        })
    }

    fn times(ticks: &[Clock]) -> Vec<i64> {
        ticks
            .iter()
            .map(|tick| tick.current_time_in_nanoseconds)
            .collect()
    }

    /// The first step ticks at once, on its frame's time: frame 0, no delta.
    #[test]
    fn the_first_tick_falls_on_the_first_step() {
        let (ticks, next) = ten_hertz().ticks_due(None, 5, false, ModeKind::Await);
        assert_eq!(times(&ticks), [5]);
        assert_eq!(
            (ticks[0].frame_index, ticks[0].frame_delta),
            (0, Duration::ZERO)
        );
        assert_eq!(next.next_tick_in_nanoseconds, 5 + PERIOD_IN_NANOSECONDS);
    }

    /// Between two ticks, a frame runs none; past several, it runs each, a
    /// period apart.
    #[test]
    fn a_frame_runs_the_ticks_due_by_its_time() {
        let rate = ten_hertz();
        let (ticks, _) =
            rate.ticks_due(schedule(100_000_000, 1), 50_000_000, false, ModeKind::Await);
        assert!(ticks.is_empty());
        let (ticks, next) = rate.ticks_due(
            schedule(100_000_000, 1),
            250_000_000,
            false,
            ModeKind::Await,
        );
        assert_eq!(times(&ticks), [100_000_000, 200_000_000]);
        assert_eq!(
            ticks
                .iter()
                .map(|tick| tick.frame_index)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(ticks.iter().all(|tick| tick.frame_delta == rate.period));
        assert_eq!(next.next_tick_in_nanoseconds, 300_000_000);
    }

    /// Past the cap, the ticks still due are dropped: the next frame starts
    /// from its own time, the last tick shown fully advanced.
    #[test]
    fn past_its_cap_a_frame_falls_behind() {
        let rate = ten_hertz();
        let now = 1_000_000_000;
        let (ticks, next) = rate.ticks_due(schedule(100_000_000, 1), now, false, ModeKind::Live);
        assert_eq!(ticks.len(), 4);
        assert_eq!(next.next_tick_in_nanoseconds, now);
        assert_eq!(rate.tick_progress(Some(next), now), 1.0);
    }

    /// A jump starts the ticks again at its time, the first one telling it.
    #[test]
    fn a_jump_ticks_again_from_its_time() {
        let (ticks, _) =
            ten_hertz().ticks_due(schedule(600_000_000, 6), 300_000_000, true, ModeKind::Await);
        assert_eq!(times(&ticks), [300_000_000]);
        assert!(ticks[0].time_jump);
        assert_eq!(ticks[0].frame_index, 0);
    }

    #[test]
    fn the_tick_progress_is_how_far_the_frame_falls_between_two_ticks() {
        let rate = ten_hertz();
        assert_eq!(
            rate.tick_progress(schedule(200_000_000, 2), 150_000_000),
            0.5
        );
        assert_eq!(rate.tick_progress(None, 150_000_000), 1.0);
    }

    /// A 60th of a second, rounded to whole nanoseconds.
    const SIXTIETH: Duration = Duration::from_nanos(16_666_667);

    fn at_least(rate_in_hertz: f64) -> MinRate {
        MinRate::new(FrequencyValue(rate_in_hertz)).unwrap()
    }

    fn frame(current_time_in_nanoseconds: i64, frame_delta: Duration) -> Clock {
        Clock {
            current_time_in_nanoseconds,
            frame_delta,
            frame_index: 99,
            frame_rate_in_hertz: 60.0,
            time_jump: false,
        }
    }

    /// As few substeps as keep each at most one over the rate long - not one
    /// more for the nanosecond a 60th of a second is rounded up by.
    #[test]
    fn a_frame_is_cut_into_as_few_substeps_as_its_least_rate_allows() {
        for (rate, delta, count) in [
            (240.0, SIXTIETH, 4),
            (120.0, SIXTIETH, 2),
            (30.0, SIXTIETH, 1),
            (240.0, Duration::from_millis(50), 12),
            (100.0, Duration::from_millis(25), 3),
        ] {
            let substeps = at_least(rate).substeps(&frame(1_000_000_000, delta), 0);
            assert_eq!(substeps.len(), count, "{rate} Hz, {delta:?}");
        }
    }

    /// Equal parts of the frame's delta, each at the time its part ends, the
    /// last at the frame's, as often as their count over the frame's rate.
    #[test]
    fn substeps_cut_the_frame_evenly_up_to_its_time() {
        let now = 1_000_000_000;
        let substeps = at_least(40.0).substeps(&frame(now, Duration::from_millis(100)), 0);
        assert_eq!(
            times(&substeps),
            [now - 75_000_000, now - 50_000_000, now - 25_000_000, now]
        );
        assert!(
            substeps
                .iter()
                .all(|substep| substep.frame_delta == Duration::from_millis(25))
        );
        assert!(
            substeps
                .iter()
                .all(|substep| substep.frame_rate_in_hertz == 240.0)
        );
    }

    /// Frame 0, or a paused one, is one substep of no delta, at its time.
    #[test]
    fn a_frame_of_no_delta_is_one_substep_of_none() {
        let substeps = at_least(240.0).substeps(&frame(5, Duration::ZERO), 0);
        assert_eq!(times(&substeps), [5]);
        assert_eq!(
            (substeps[0].frame_index, substeps[0].frame_delta),
            (0, Duration::ZERO)
        );
    }

    /// The substeps count on from the index given, not from the frame's own,
    /// and only the first tells of the frame's jump.
    #[test]
    fn substeps_count_on_and_the_first_tells_the_jump() {
        let jumped = Clock {
            time_jump: true,
            ..frame(1_000_000_000, SIXTIETH)
        };
        let substeps = at_least(240.0).substeps(&jumped, 7);
        assert_eq!(
            substeps
                .iter()
                .map(|substep| (substep.frame_index, substep.time_jump))
                .collect::<Vec<_>>(),
            [(7, true), (8, false), (9, false), (10, false)]
        );
    }

    #[test]
    fn a_rate_of_zero_negative_or_not_finite_is_refused() {
        for rate in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(MinRate::new(FrequencyValue(rate)).is_err(), "{rate}");
            assert!(
                TickRate::of_rate(FrequencyValue(rate), None).is_err(),
                "{rate}"
            );
        }
    }
}
