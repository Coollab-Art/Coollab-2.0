use crate::UiNodePath;
use crate::clock::Clock;
use crate::debug_options::FAULT_CALL;
use crate::jobs::ModeKind;
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::{EventValue, FrequencyValue, NormalizedValue, TimePointValue, Value};
use slots::{ClockRole, InheritedRole, NANOSECONDS_PER_SECOND};
use std::num::NonZeroU32;
use std::time::Duration;
use utils::Clamped;

/// Calls `function` with its arguments, each read from a pin: a scene placed
/// in a graph, whose code is a function of the executable rather than pasted into
/// its caller. Its outputs are the callee's, which the callee keeps: a call
/// is never published itself (`FunctionAnalysis`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpCall {
    #[callee]
    pub function: DataFunctionId,
    /// One per parameter of `function`, in its order.
    pub arguments: Vec<UntypedInputPin>,
    /// Its call site, if a UiNode placed it: the call's identity across
    /// recompiles (`CallingOp::Placed`: carrying the state over finds the call
    /// by it), its outermost UiNode the one the errors and the costs of
    /// everything it runs are attributed to, through the call path - never the
    /// callee's origins,
    /// which two placements share. Part of the function holding it, so two
    /// scenes of identical code placing calls by two different UiNodes stay
    /// two functions, but not of its configuration's key: two placements of a
    /// scene with the same arguments compute the same output, and share it
    /// (`224-Scenes as Called Functions.md`, `229-State Across Recompiles.md`).
    #[not_keyed]
    pub call_site: Option<UiNodePath>,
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
    /// Once per step of its caller, cut into substeps no longer than one
    /// period of a minimum rate.
    Min(#[input_pins] MinRate),
    /// At a fixed rate, on its caller's clock.
    Fixed(#[input_pins] FixedRate),
}

/// A call stepping its callee every frame, cut into substeps no longer than
/// one period of a minimum rate: each frame, a step of its callee's step
/// half per substep, on the substep's clock (`SubstepRate::substeps`), then
/// its output on the frame's. Nothing is left over between two frames, so
/// it gives no `tick_progress`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct MinRate {
    /// Read each frame (`SubstepRate::new`).
    pub rate: InputPin<DtyFrequency>,
    /// A rate it substeps at least at too, read each frame: it substeps at the
    /// higher of the two.
    pub floor: Option<InputPin<DtyFrequency>>,
    /// How many substeps a live frame runs at most (`SubstepRate`).
    pub max_substeps_per_frame: Option<NonZeroU32>,
    /// The caller's clock, which each frame's substeps are cut from.
    pub current_time: InputPin<DtyTimePoint>,
    pub frame_delta: InputPin<DtyDuration>,
    pub frame_rate: InputPin<DtyFrequency>,
    pub time_jump: InputPin<DtyEvent>,
}

/// A call stepping its callee at a fixed rate: each frame, the ticks due on
/// its caller's clock, each a step of its callee's step half on the tick's
/// clock - given to the callee's parameters playing a part of the clock -
/// then its output on the frame's, with its `tick_progress`
/// (`251-Fixed-Rate Calls.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct FixedRate {
    /// Read each frame (`TickRate::new`).
    pub rate: InputPin<DtyFrequency>,
    /// How many ticks a live frame runs at most (`TickRate`).
    pub max_ticks_per_frame: Option<NonZeroU32>,
    /// The caller's clock, which the ticks are scheduled on.
    pub current_time: InputPin<DtyTimePoint>,
    pub time_jump: InputPin<DtyEvent>,
}

/// The minimum rate a call substeps its callee at: what a [`MinRate`] reads
/// from its pin, each frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubstepRate {
    /// The longest a substep lasts, rounded up to whole nanoseconds, so a
    /// frame delta rounded up - a 60th of a second - takes no extra substep.
    longest_substep_in_nanoseconds: u64,
    /// How many substeps a live frame runs at most, each longer than one
    /// period past it - the scene loses accuracy rather than freezing the
    /// preview; `None` runs as many as the frame takes. As many as it takes
    /// run when awaited (exports, tests).
    max_substeps_per_frame: Option<NonZeroU32>,
}

impl SubstepRate {
    /// A rate of 0 Hz asks for no substep: a frame is one step, whatever its
    /// delta.
    pub fn new(rate: FrequencyValue, max_substeps_per_frame: Option<NonZeroU32>) -> Result<Self> {
        let longest_substep_in_nanoseconds = if rate.0 == 0.0 {
            u64::MAX
        } else {
            period_in_nanoseconds(&rate, f64::ceil)?.unsigned_abs()
        };
        Ok(Self {
            longest_substep_in_nanoseconds,
            max_substeps_per_frame,
        })
    }

    /// Cuts `frame` into the fewest equal substeps no longer than one period
    /// of the rate (at least one, and live, at most `max_substeps_per_frame`),
    /// each its clock, indexed from `first_index`, and whether the cap made
    /// them longer. Only the first carries the frame's jump, and each runs at
    /// the frame's nominal rate times the count a frame of that rate takes
    /// (`272-Substepped Calls.md`).
    fn substeps(
        &self,
        frame: &CallerFrame,
        first_index: i64,
        mode: ModeKind,
    ) -> Result<(Vec<Clock>, SubstepLength)> {
        // In nanoseconds, a frame delta coming from a time fits an `i64`.
        let delta = i64::try_from(frame.delta.as_nanos())
            .internal_context("a frame lasts longer than a time holds")?;
        let (count, length) = self.count(delta.unsigned_abs(), mode);
        // From the nominal rates rather than the delta, so it does not move
        // with a delta jittering around one period of the caller.
        let frame_rate_in_hertz =
            frame.rate.0 * self.count(frame.period_in_nanoseconds, mode).0 as f64;
        // Where each substep starts, then where the last ends, from the
        // frame's start, exact in `i128`.
        let bounds: Vec<i64> = (0..=count)
            .map(|part| (i128::from(delta) * i128::from(part) / i128::from(count)) as i64)
            .collect();
        let clocks = bounds
            .iter()
            .zip(bounds.iter().skip(1))
            .zip(0..)
            .map(|((start, end), offset)| {
                Ok(Clock {
                    current_time_in_nanoseconds: frame
                        .end_in_nanoseconds
                        .checked_sub(delta - end)
                        .internal_context("a frame starts before the earliest time")?,
                    frame_delta: Duration::from_nanos((end - start).unsigned_abs()),
                    frame_index: first_index + offset,
                    step_index: first_index + offset,
                    frame_rate_in_hertz,
                    time_jump: frame.time_jump && offset == 0,
                })
            })
            .collect::<Result<_>>()?;
        Ok((clocks, length))
    }

    /// How many substeps cut `delta_in_nanoseconds`: the fewest no longer
    /// than one period - at least one, a frame of no delta (frame 0, a
    /// pause) being one substep of none - capped live, and whether the cap
    /// made them longer.
    fn count(&self, delta_in_nanoseconds: u64, mode: ModeKind) -> (u64, SubstepLength) {
        let count = delta_in_nanoseconds
            .div_ceil(self.longest_substep_in_nanoseconds)
            .max(1);
        match live_cap(self.max_substeps_per_frame, mode) {
            Some(cap) if count > u64::from(cap.get()) => {
                (u64::from(cap.get()), SubstepLength::Capped)
            }
            _ => (count, SubstepLength::WithinThePeriod),
        }
    }
}

/// Whether a frame's substeps keep within one period of the minimum rate, or
/// a live cap made them longer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubstepLength {
    WithinThePeriod,
    /// The scene integrates with a step longer than its author declared safe.
    Capped,
}

/// What a call at a minimum rate reads of its caller's frame, which it cuts
/// into substeps.
#[derive(Debug, Clone)]
struct CallerFrame {
    /// The frame's current time.
    end_in_nanoseconds: i64,
    delta: Duration,
    rate: FrequencyValue,
    /// One over `rate`, rounded to the nearest whole nanosecond, as a
    /// driver's frame delta is: a frame's nominal delta.
    period_in_nanoseconds: u64,
    time_jump: bool,
}

impl CallerFrame {
    /// A user error for a rate of 0, negative or not finite.
    fn new(
        end_in_nanoseconds: i64,
        delta: Duration,
        rate: FrequencyValue,
        time_jump: bool,
    ) -> Result<Self> {
        let period_in_nanoseconds = period_in_nanoseconds(&rate, f64::round)?;
        Ok(Self {
            end_in_nanoseconds,
            delta,
            rate,
            period_in_nanoseconds: period_in_nanoseconds.unsigned_abs(),
            time_jump,
        })
    }
}

/// A fixed rate a call ticks its callee at, on its caller's clock: what a
/// [`FixedRate`] reads from its pin, each frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TickRate {
    /// Between two ticks, rounded to the nearest whole nanosecond, as a
    /// driver's frame delta is.
    period_in_nanoseconds: i64,
    /// How many ticks a live frame runs at most, falling behind past it -
    /// time slows - rather than taking ever longer; `None` runs every tick
    /// due. Every tick due runs when awaited (exports, tests).
    max_ticks_per_frame: Option<NonZeroU32>,
}

impl TickRate {
    pub fn new(rate: FrequencyValue, max_ticks_per_frame: Option<NonZeroU32>) -> Result<Self> {
        Ok(Self {
            period_in_nanoseconds: period_in_nanoseconds(&rate, f64::round)?,
            max_ticks_per_frame,
        })
    }

    fn period(&self) -> Duration {
        Duration::from_nanos(self.period_in_nanoseconds.unsigned_abs())
    }

    /// The ticks due by `now_in_nanoseconds`, each its clock, and the
    /// schedule after them: the first one at `now_in_nanoseconds` when there
    /// is none yet, or after a jump, which restarts the frame index but not
    /// the step index, counting on from `first_step_index`. Live, past
    /// `max_ticks_per_frame`, the ticks still due are dropped: the call falls
    /// behind.
    fn ticks_due(
        &self,
        schedule: Option<TickSchedule>,
        now_in_nanoseconds: i64,
        jumped: bool,
        first_step_index: i64,
        mode: ModeKind,
    ) -> (Vec<Clock>, TickSchedule) {
        let max_ticks = live_cap(self.max_ticks_per_frame, mode);
        let frame_rate_in_hertz = 1.0 / self.period().as_secs_f64();
        let mut schedule = match schedule {
            Some(schedule) if !jumped => schedule,
            _ => TickSchedule {
                next_tick_in_nanoseconds: now_in_nanoseconds,
                next_frame_index: 0,
            },
        };
        let mut due = Vec::new();
        let mut next_step_index = first_step_index;
        while schedule.next_tick_in_nanoseconds <= now_in_nanoseconds
            && max_ticks.is_none_or(|max_ticks| due.len() < max_ticks.get() as usize)
        {
            let first = schedule.next_frame_index == 0;
            due.push(Clock {
                current_time_in_nanoseconds: schedule.next_tick_in_nanoseconds,
                frame_delta: if first { Duration::ZERO } else { self.period() },
                frame_index: schedule.next_frame_index,
                step_index: next_step_index,
                frame_rate_in_hertz,
                time_jump: jumped && due.is_empty(),
            });
            schedule.next_tick_in_nanoseconds += self.period_in_nanoseconds;
            schedule.next_frame_index += 1;
            next_step_index += 1;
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
        let last_tick = schedule.next_tick_in_nanoseconds - self.period_in_nanoseconds;
        ((now_in_nanoseconds - last_tick) as f64 / self.period_in_nanoseconds as f64)
            .clamped(0.0, 1.0)
    }
}

/// How many steps of its callee a call at a rate of its own runs at most in
/// a frame of `mode`: `max_steps_per_frame` live, every one due when awaited
/// (exports, tests), which must render the time asked.
fn live_cap(max_steps_per_frame: Option<NonZeroU32>, mode: ModeKind) -> Option<NonZeroU32> {
    match mode {
        ModeKind::Live => max_steps_per_frame,
        ModeKind::Await => None,
    }
}

/// A user error on a minimum rate below 0 Hz, infinite or not a number:
/// checked before the higher of a rate and its floor is taken, which would
/// hide it.
fn verify_min_rate(&FrequencyValue(rate_in_hertz): &FrequencyValue) -> Result<()> {
    if rate_in_hertz.is_finite() && rate_in_hertz >= 0.0 {
        return Ok(());
    }
    Err(
        user_error!("a minimum rate of {rate_in_hertz} Hz is not supported")
            .fix("give a rate of 0 Hz or more"),
    )
}

/// The shortest period a call steps at.
const MIN_PERIOD_IN_NANOSECONDS: f64 = 1.0;

/// The highest rate a call steps at.
pub const MAX_RATE_IN_HERTZ: f64 = NANOSECONDS_PER_SECOND / MIN_PERIOD_IN_NANOSECONDS;

/// A user error unless a call can step at `rate`: its period neither
/// shorter than a nanosecond nor longer than a time holds.
pub fn verify_rate(rate: &FrequencyValue) -> Result<()> {
    period_in_nanoseconds(rate, f64::round).map(|_| ())
}

/// One over a rate a call reads from a pin, in whole nanoseconds as `round`
/// rounds them: a user error unless the period is between
/// `MIN_PERIOD_IN_NANOSECONDS` and what a time holds.
fn period_in_nanoseconds(
    &FrequencyValue(rate_in_hertz): &FrequencyValue,
    round: fn(f64) -> f64,
) -> Result<i64> {
    let period = NANOSECONDS_PER_SECOND / rate_in_hertz;
    // A rate of 0, negative or not finite gives a period out of the range
    // too, a NaN included.
    let longest_period = i64::MAX as f64;
    if !(MIN_PERIOD_IN_NANOSECONDS..longest_period).contains(&period) {
        let lowest_rate = NANOSECONDS_PER_SECOND / longest_period;
        return Err(
            user_error!("a rate of {rate_in_hertz} Hz is not supported").fix(format!(
                "give a rate above {lowest_rate:.1e} Hz, up to {MAX_RATE_IN_HERTZ:e} Hz"
            )),
        );
    }
    Ok(round(period) as i64)
}

/// When a fixed-rate call ticks next, kept with its callee's steps
/// (`CallSteps`), carried over a recompile that keeps it at a fixed rate.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TickSchedule {
    /// When the next tick falls, on the caller's clock.
    next_tick_in_nanoseconds: i64,
    next_frame_index: i64,
}

impl OpCall {
    /// The call of the function it runs, its only one.
    pub(crate) const FUNCTION_CALLEE: CallIndex = CallIndex::Fixed(0);

    /// Its one call, its arguments read from its pins - and at a rate of its
    /// own, in a step, the steps of its callee before it, its output then
    /// made on the frame's clock: at a fixed rate, the ticks due, with how
    /// far the frame falls between two ticks; at a minimum rate, the frame's
    /// substeps.
    fn plan(&self, ctx: &mut PlanContext<'_>) -> Result<CallPlan> {
        let pins: Vec<PlannedArgument> = (0..self.arguments.len())
            .map(PlannedArgument::Pin)
            .collect();
        let (callee_steps, output_arguments) = match &self.rate {
            CallRate::EveryFrame => {
                return Ok(CallPlan::calls(
                    self.choice_key(),
                    vec![PlannedCall::whole(Self::FUNCTION_CALLEE, pins)],
                    Some(0),
                ));
            }
            CallRate::Min(min_rate) => self.plan_min_rate(min_rate, ctx, pins)?,
            CallRate::Fixed(fixed_rate) => self.plan_fixed_rate(fixed_rate, ctx, pins)?,
        };
        let output = PlannedCall {
            callee: Self::FUNCTION_CALLEE,
            arguments: output_arguments,
            half: CallHalf::Output,
        };
        Ok(CallPlan {
            callee_steps,
            ..CallPlan::calls(self.choice_key(), vec![output], Some(0))
        })
    }

    fn fails_by_fault(&self) -> bool {
        FAULT_CALL.is_on() && self.call_site.is_some()
    }

    /// What its plan's choice is keyed by: whether it fails by
    /// `fault.call_error`, so switching the option computes the call again
    /// instead of serving its output from before. Read here rather than set
    /// on the op when compiling: a scene compiled once keeps the ops it was
    /// compiled with, so its calls would keep the option's old state.
    fn choice_key(&self) -> Key {
        Key::of(&self.fails_by_fault())
    }

    /// In a step, the frame's substeps, unless this step already ran them;
    /// and its output's arguments, `pins`.
    fn plan_min_rate(
        &self,
        min_rate: &MinRate,
        ctx: &mut PlanContext<'_>,
        pins: Vec<PlannedArgument>,
    ) -> Result<(Vec<PlannedCall>, Vec<PlannedArgument>)> {
        if ctx.pull_kind() == PullKind::Render || !ctx.first_to_substep()? {
            return Ok((Vec::new(), pins));
        }
        let rate_error_context = rate_error_context(ctx);
        let rate = ctx.resolve(&min_rate.rate)?;
        verify_min_rate(&rate).with_context(|| rate_error_context.clone())?;
        let floor = match &min_rate.floor {
            Some(floor) => Some(ctx.resolve(floor)?),
            None => None,
        };
        if let Some(floor) = &floor {
            verify_min_rate(floor).with_context(|| rate_error_context.clone())?;
        }
        let highest = match floor {
            Some(floor) if floor.0 > rate.0 => floor,
            _ => rate,
        };
        let rate = SubstepRate::new(highest, min_rate.max_substeps_per_frame)
            .with_context(|| rate_error_context.clone())?;
        let frame = CallerFrame::new(
            ctx.resolve(&min_rate.current_time)?.0,
            ctx.resolve(&min_rate.frame_delta)?
                .try_to_duration()
                .with_context(|| rate_error_context.clone())
                .fix("wire a frame delta of at least 0 into the scene")?,
            ctx.resolve(&min_rate.frame_rate)?,
            ctx.resolve(&min_rate.time_jump)?.triggered(),
        )
        .with_context(|| rate_error_context.clone())
        .fix("wire a frame rate above 0 into the scene")?;
        let first_index =
            i64::try_from(ctx.callee_step_count()?).internal_context("too many steps to index")?;
        let (clocks, length) = rate.substeps(&frame, first_index, ctx.mode())?;
        match length {
            SubstepLength::WithinThePeriod => {}
            SubstepLength::Capped => ctx.warn(
                user_error!(
                    "{}: a frame runs only {} substeps, each longer than one period of the minimum rate, so the scene may lose accuracy",
                    rate_error_context,
                    clocks.len()
                )
                .fix("lower the minimum rate, or render at a higher frame rate"),
            ),
        }
        Ok((callee_step_calls(ctx, &pins, &clocks)?, pins))
    }

    /// In a step, the ticks due, which it keeps the schedule of; and its
    /// output's arguments, `pins` but for `tick_progress`.
    fn plan_fixed_rate(
        &self,
        fixed_rate: &FixedRate,
        ctx: &mut PlanContext<'_>,
        pins: Vec<PlannedArgument>,
    ) -> Result<(Vec<PlannedCall>, Vec<PlannedArgument>)> {
        let rate_error_context = rate_error_context(ctx);
        let rate = TickRate::new(
            ctx.resolve(&fixed_rate.rate)?,
            fixed_rate.max_ticks_per_frame,
        )
        .with_context(|| rate_error_context.clone())?;
        let TimePointValue(now_in_nanoseconds) = ctx.resolve(&fixed_rate.current_time)?;
        let (ticks, schedule) = match ctx.pull_kind() {
            PullKind::Step => {
                let jumped = ctx.resolve(&fixed_rate.time_jump)?.triggered();
                let first_step_index = i64::try_from(ctx.callee_step_count()?)
                    .internal_context("too many steps to index")?;
                let (clocks, next) = rate.ticks_due(
                    ctx.tick_schedule()?,
                    now_in_nanoseconds,
                    jumped,
                    first_step_index,
                    ctx.mode(),
                );
                ctx.set_tick_schedule(next)?;
                (callee_step_calls(ctx, &pins, &clocks)?, Some(next))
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
                parameter.inherited_role() == Some(&InheritedRole::TickProgress)
            })
            .map(|(&index, _)| (index, progress.clone()));
        let output_arguments = with_values(&pins, tick_progress_parameters)?;
        Ok((ticks, output_arguments))
    }
}

/// What an error of the update rate of the op `ctx` plans says it was doing.
fn rate_error_context(ctx: &PlanContext<'_>) -> String {
    match ctx.op_label() {
        Some(label) => format!("the update rate of '{label}'"),
        None => "the update rate of a scene".to_owned(),
    }
}

/// A call of the callee's step half per clock, with the arguments
/// `step_arguments` gives that clock's step.
fn callee_step_calls(
    ctx: &PlanContext<'_>,
    pins: &[PlannedArgument],
    clocks: &[Clock],
) -> Result<Vec<PlannedCall>> {
    let parameters = ctx.callee_parameters(OpCall::FUNCTION_CALLEE)?;
    let clock_parameters: Vec<(usize, ClockRole)> = (parameters.iter())
        .filter_map(|(&index, parameter)| match parameter.inherited_role() {
            Some(InheritedRole::Clock(role)) => Some((index, *role)),
            _ => None,
        })
        .collect();
    let event_parameters: Vec<usize> = (parameters.iter())
        .filter(|(_, parameter)| match &parameter.data_type {
            DataType::Slot(slot_type) => slot_type.is_event(),
            DataType::Plumbing { .. } | DataType::AnyImage { .. } | DataType::ValueFunction(_) => {
                false
            }
        })
        .map(|(&index, _)| index)
        .collect();
    let calls = step_arguments(pins, &clock_parameters, &event_parameters, clocks)?;
    Ok((calls.into_iter())
        .map(|arguments| PlannedCall {
            callee: OpCall::FUNCTION_CALLEE,
            arguments,
            half: CallHalf::StepHalf,
        })
        .collect())
}

/// The arguments of the callee's step per clock: `pins`, but for the
/// parameters playing a part of the clock (`clock_parameters`), given that
/// clock's, and the Event parameters (`event_parameters`), untriggered in
/// every step but the first.
// A frame's events happened before its first step, never during a substep.
// TODO(Time) a fixed-rate frame with no tick due drops its events: carry them
// to the next tick.
fn step_arguments(
    pins: &[PlannedArgument],
    clock_parameters: &[(usize, ClockRole)],
    event_parameters: &[usize],
    clocks: &[Clock],
) -> Result<Vec<Vec<PlannedArgument>>> {
    let later_steps = with_values(
        pins,
        (event_parameters.iter()).map(|&index| (index, Value::Event(EventValue::default()))),
    )?;
    (clocks.iter())
        .enumerate()
        .map(|(step, clock)| {
            let clock_values = clock_parameters
                .iter()
                .map(|&(index, role)| (index, clock.value_of(role)));
            let arguments = match step {
                0 => pins,
                _ => &later_steps,
            };
            with_values(arguments, clock_values)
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
        // After its callee ran, so the innermost placed call fails first and
        // the error crosses every call placing it.
        if self.fails_by_fault() {
            return Err(user_error!(
                "a pretend error in a call, from the debug option `fault.call_error`"
            ));
        }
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
        keying: Keying::Plan(Planner {
            callees: |op, _| Ok(Callees::Fixed(vec![op.function])),
            argument_pins: |op| op.arguments.iter().map(|argument| argument.from).collect(),
            forwarded_roles: |_| None,
            // A fixed rate's schedule moves only with its current time and
            // its jump, which key it already, and reaches its output call's
            // key through the tick progress it gives; a minimum rate's
            // substeps, indexed by its callee's steps, reach only its
            // callee's step half, which runs in every step.
            reads_state: false,
            state_change: |op| match op.rate {
                CallRate::EveryFrame => PlanStateChange::Nothing,
                CallRate::Min(_) | CallRate::Fixed(_) => PlanStateChange::CalleeSteps,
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
    use crate::NodeId;

    /// Two placements of one scene compute one output, but the functions
    /// placing it by two different UiNodes are two functions: each keeps its
    /// calls' states under its own UiNodes.
    #[test]
    fn the_node_placing_a_call_enters_the_function_id_but_not_the_op_key() {
        let mut functions = ExecutableBuilder::new();
        let scene = functions.add(DataFunction::default()).unwrap();
        let call_site = |node| {
            Operation::Call(OpCall {
                function: scene,
                arguments: vec![],
                call_site: Some(UiNodePath::of_ui_node(NodeId::new(0, node))),
                rate: CallRate::EveryFrame,
            })
        };
        assert_eq!(
            call_site(1).kind_and_configuration_key(),
            call_site(2).kind_and_configuration_key()
        );
        let placing = |node| DataFunctionCode {
            operations: vec![call_site(node)],
            ..DataFunctionCode::default()
        };
        assert_ne!(
            functions.add(placing(1)).unwrap(),
            functions.add(placing(2)).unwrap()
        );
    }

    const PERIOD_IN_NANOSECONDS: i64 = 100_000_000;

    fn ten_hertz() -> TickRate {
        TickRate::new(FrequencyValue(10.0), NonZeroU32::new(4)).unwrap()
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
        let (ticks, next) = ten_hertz().ticks_due(None, 5, false, 0, ModeKind::Await);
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
        let (ticks, _) = rate.ticks_due(
            schedule(100_000_000, 1),
            50_000_000,
            false,
            1,
            ModeKind::Await,
        );
        assert!(ticks.is_empty());
        let (ticks, next) = rate.ticks_due(
            schedule(100_000_000, 1),
            250_000_000,
            false,
            1,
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
        assert!(
            ticks
                .iter()
                .all(|tick| tick.frame_delta == Duration::from_nanos(PERIOD_IN_NANOSECONDS as u64))
        );
        assert_eq!(next.next_tick_in_nanoseconds, 300_000_000);
    }

    /// Past the cap, the ticks still due are dropped: the next frame starts
    /// from its own time, the last tick shown fully advanced.
    #[test]
    fn past_its_cap_a_frame_falls_behind() {
        let rate = ten_hertz();
        let now = 1_000_000_000;
        let (ticks, next) = rate.ticks_due(schedule(100_000_000, 1), now, false, 1, ModeKind::Live);
        assert_eq!(ticks.len(), 4);
        assert_eq!(next.next_tick_in_nanoseconds, now);
        assert_eq!(rate.tick_progress(Some(next), now), 1.0);
    }

    /// A jump starts the ticks again at its time, the first one telling it,
    /// its frame index from 0 - but not its step index, which never repeats.
    #[test]
    fn a_jump_ticks_again_from_its_time() {
        let (ticks, _) = ten_hertz().ticks_due(
            schedule(600_000_000, 6),
            300_000_000,
            true,
            9,
            ModeKind::Await,
        );
        assert_eq!(times(&ticks), [300_000_000]);
        assert!(ticks[0].time_jump);
        assert_eq!((ticks[0].frame_index, ticks[0].step_index), (0, 9));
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

    /// At most 4 substeps per live frame.
    fn substep_rate(rate_in_hertz: f64) -> SubstepRate {
        SubstepRate::new(FrequencyValue(rate_in_hertz), NonZeroU32::new(4)).unwrap()
    }

    /// A frame of a 60 Hz caller.
    fn frame(end_in_nanoseconds: i64, delta: Duration) -> CallerFrame {
        CallerFrame::new(end_in_nanoseconds, delta, FrequencyValue(60.0), false).unwrap()
    }

    /// As few substeps as keep each no longer than one period of the rate -
    /// not one more for the nanosecond a 60th of a second is rounded up by,
    /// whichever way one period of the rate rounds.
    #[test]
    fn a_frame_is_cut_into_as_few_substeps_as_its_minimum_rate_allows() {
        for (rate, delta, count) in [
            (240.0, SIXTIETH, 4),
            (120.0, SIXTIETH, 2),
            (60.0, SIXTIETH, 1),
            (30.0, SIXTIETH, 1),
            (240.0, Duration::from_millis(50), 12),
            (100.0, Duration::from_millis(25), 3),
        ] {
            let (substeps, _) = substep_rate(rate)
                .substeps(&frame(1_000_000_000, delta), 0, ModeKind::Await)
                .unwrap();
            assert_eq!(substeps.len(), count, "{rate} Hz, {delta:?}");
        }
    }

    /// Equal parts of the frame's delta, each at the time its part ends, the
    /// last at the frame's.
    #[test]
    fn substeps_cut_the_frame_evenly_up_to_its_time() {
        let now = 1_000_000_000;
        let (substeps, _) = substep_rate(40.0)
            .substeps(&frame(now, Duration::from_millis(100)), 0, ModeKind::Await)
            .unwrap();
        assert_eq!(
            times(&substeps),
            [now - 75_000_000, now - 50_000_000, now - 25_000_000, now]
        );
        assert!(
            substeps
                .iter()
                .all(|substep| substep.frame_delta == Duration::from_millis(25))
        );
    }

    /// Live, a frame runs at most its cap of substeps, each longer than one
    /// period of the rate: the scene loses accuracy rather than freezing the
    /// preview. Awaited, it runs every one.
    #[test]
    fn past_its_cap_a_live_frame_runs_longer_substeps() {
        let now = 1_000_000_000;
        let rate = substep_rate(100_000.0);
        let (live, live_length) = rate
            .substeps(&frame(now, SIXTIETH), 0, ModeKind::Live)
            .unwrap();
        assert_eq!(
            times(&live),
            [now - 12_500_001, now - 8_333_334, now - 4_166_667, now]
        );
        assert!(
            live.iter()
                .all(|substep| substep.frame_rate_in_hertz == 240.0)
        );
        let (awaited, awaited_length) = rate
            .substeps(&frame(now, SIXTIETH), 0, ModeKind::Await)
            .unwrap();
        assert_eq!(awaited.len(), 1667);
        assert_eq!(
            (live_length, awaited_length),
            (SubstepLength::Capped, SubstepLength::WithinThePeriod)
        );
    }

    /// Under its cap, a live frame's substeps keep within one period: nothing
    /// to warn of.
    #[test]
    fn under_its_cap_a_live_frame_keeps_within_the_period() {
        let (substeps, length) = substep_rate(240.0)
            .substeps(&frame(1_000_000_000, SIXTIETH), 0, ModeKind::Live)
            .unwrap();
        assert_eq!(
            (substeps.len(), length),
            (4, SubstepLength::WithinThePeriod)
        );
    }

    /// A substep's frame rate is its caller's times as many substeps as one
    /// of its frames nominally takes, whatever the frame's delta: at 240 Hz
    /// in a 60 Hz caller, 240 whether a frame lasts 16 ms (4 substeps) or 17
    /// (5).
    #[test]
    fn a_substep_frame_rate_follows_the_nominal_rates_not_the_delta() {
        for delta in [16, 17] {
            let (substeps, _) = substep_rate(240.0)
                .substeps(
                    &frame(1_000_000_000, Duration::from_millis(delta)),
                    0,
                    ModeKind::Await,
                )
                .unwrap();
            assert!(
                substeps
                    .iter()
                    .all(|substep| substep.frame_rate_in_hertz == 240.0),
                "{delta} ms"
            );
        }
    }

    /// Frame 0, or a paused one, is one substep of no delta, at its time.
    #[test]
    fn a_frame_of_no_delta_is_one_substep_of_none() {
        let (substeps, _) = substep_rate(240.0)
            .substeps(&frame(5, Duration::ZERO), 0, ModeKind::Await)
            .unwrap();
        assert_eq!(times(&substeps), [5]);
        assert_eq!(
            (substeps[0].frame_index, substeps[0].frame_delta),
            (0, Duration::ZERO)
        );
    }

    /// The substeps count on from the index given, their step index with
    /// their frame index, and only the first tells of the frame's jump.
    #[test]
    fn substeps_count_on_and_the_first_tells_the_jump() {
        let jumped = CallerFrame {
            time_jump: true,
            ..frame(1_000_000_000, SIXTIETH)
        };
        let (substeps, _) = substep_rate(240.0)
            .substeps(&jumped, 7, ModeKind::Await)
            .unwrap();
        assert_eq!(
            substeps
                .iter()
                .map(|substep| (substep.frame_index, substep.step_index, substep.time_jump))
                .collect::<Vec<_>>(),
            [(7, 7, true), (8, 8, false), (9, 9, false), (10, 10, false)]
        );
    }

    /// A frame's event triggers its first substep alone, while a parameter
    /// playing a part of the clock takes each substep's own - a clock's
    /// event, the jump, included.
    #[test]
    fn an_event_triggers_the_first_substep_only() {
        let jumped = CallerFrame {
            time_jump: true,
            ..frame(1_000_000_000, SIXTIETH)
        };
        let (substeps, _) = substep_rate(240.0)
            .substeps(&jumped, 0, ModeKind::Await)
            .unwrap();
        let pins: Vec<_> = (0..3).map(PlannedArgument::Pin).collect();
        let steps = step_arguments(&pins, &[(2, ClockRole::TimeJump)], &[1, 2], &substeps).unwrap();
        let triggered = |argument: &PlannedArgument| match argument {
            PlannedArgument::Pin(_) => None,
            PlannedArgument::Data(KeyedData {
                data: Data::Value(Value::Event(event)),
                ..
            }) => Some(event.triggered()),
            argument => panic!("{argument:?} is no event"),
        };
        assert_eq!(
            (steps.iter())
                .map(|arguments| (triggered(&arguments[1]), triggered(&arguments[2])))
                .collect::<Vec<_>>(),
            [
                (None, Some(true)),
                (Some(false), Some(false)),
                (Some(false), Some(false)),
                (Some(false), Some(false)),
            ]
        );
        assert!(matches!(steps[3][0], PlannedArgument::Pin(0)));
    }

    /// Its period would be zero, or longer than a time holds - but a minimum
    /// rate of 0 Hz is one substep a frame.
    #[test]
    fn a_rate_of_zero_negative_not_finite_or_out_of_range_is_refused() {
        for rate in [0.0, -1.0, f64::NAN, f64::INFINITY, 2e9, 1e-11] {
            assert_eq!(
                SubstepRate::new(FrequencyValue(rate), None).is_err(),
                rate != 0.0,
                "{rate}"
            );
            assert!(TickRate::new(FrequencyValue(rate), None).is_err(), "{rate}");
            assert!(
                CallerFrame::new(0, SIXTIETH, FrequencyValue(rate), false).is_err(),
                "{rate}"
            );
        }
    }
}
