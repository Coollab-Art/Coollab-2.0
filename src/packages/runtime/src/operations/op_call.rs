use crate::clock::Clock;
use crate::jobs::ModeKind;
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::{DurationValue, NormalizedValue, TimePointValue, Value};
use slots::{ClockRole, InheritedRole, Role};
use std::num::NonZeroU32;
use std::time::Duration;

/// A UiNode, by an identity that survives every edit: what a
/// call keeps its state under across a recompile (`CallPath`). Opaque - the
/// app derives it from its own UiNode identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AuthoredId(pub u64);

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
    pub placed_by: Option<AuthoredId>,
    /// `None` steps its callee once per step of its caller.
    #[input_pins]
    pub fixed_rate: Option<FixedRate>,
}

/// How often a call steps its callee.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpdateRate {
    /// Once per step of its caller.
    EveryFrame,
    Fixed(TickRate),
}

/// A fixed rate a call ticks its callee at, on its caller's clock.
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

    /// `rate_in_hertz` ticks per second, at most 4 per live frame.
    pub fn at(rate_in_hertz: f64) -> Result<Self> {
        let period = Duration::try_from_secs_f64(1.0 / rate_in_hertz)
            .ok()
            .filter(|period| !period.is_zero())
            .with_context(|| format!("an update rate of {rate_in_hertz} Hz is not supported"))
            .fix("give a rate above 0 Hz")?;
        // TODO(Time) the cap is a guess: measure it.
        Self::new(period, NonZeroU32::new(4))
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

/// A call stepping its callee at a rate of its own: each frame, the ticks
/// due on its caller's clock, each a step of its callee's step half on the
/// tick's clock - given to the callee's parameters playing a part of the
/// clock - then its output on the frame's, with its `tick_progress`
/// (`251-Fixed-Rate Calls.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct FixedRate {
    pub rate: TickRate,
    /// The caller's clock, which the ticks are scheduled on.
    pub current_time: InputPin<DtyTimePoint>,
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
            fixed_rate,
        } = self;
        Key::of(&(label, function, arguments, fixed_rate))
    }

    /// Its one call, its arguments read from its pins - and at a fixed rate,
    /// in a step, the ticks due before it, its output then made on the
    /// frame's clock with how far it falls between two ticks.
    fn plan(&self, ctx: &mut PlanContext<'_>) -> Result<CallPlan> {
        let pins: Vec<PlannedArgument> = (0..self.arguments.len())
            .map(PlannedArgument::Pin)
            .collect();
        let Some(fixed_rate) = &self.fixed_rate else {
            return Ok(CallPlan::calls(
                Key::of(&()),
                vec![PlannedCall::whole(Self::FUNCTION_CALLEE, pins)],
                Some(0),
            ));
        };
        // The callee's parameters playing a part of the clock, and those
        // playing `tick_progress`, by index.
        let mut clock_parameters = Vec::new();
        let mut tick_progress_parameters = Vec::new();
        for (&index, parameter) in ctx.callee_parameters(Self::FUNCTION_CALLEE)? {
            match parameter.role.as_ref().and_then(Role::inherited) {
                Some(InheritedRole::Clock(role)) => clock_parameters.push((index, *role)),
                Some(InheritedRole::TickProgress) => tick_progress_parameters.push(index),
                Some(
                    InheritedRole::CurrentDate
                    | InheritedRole::RenderSize { .. }
                    | InheritedRole::OutputEncoding,
                )
                | None => {}
            }
        }
        let TimePointValue(now_in_nanoseconds) = ctx.resolve(&fixed_rate.current_time)?;
        let (ticks, schedule) = match ctx.pull_kind() {
            PullKind::Step => plan_ticks(
                fixed_rate,
                ctx,
                &pins,
                &clock_parameters,
                now_in_nanoseconds,
            )?,
            PullKind::Render => (Vec::new(), ctx.tick_schedule()?),
        };
        let progress = Value::Normalized(NormalizedValue(
            fixed_rate.rate.tick_progress(schedule, now_in_nanoseconds),
        ));
        let output = PlannedCall {
            callee: Self::FUNCTION_CALLEE,
            arguments: with_values(
                &pins,
                tick_progress_parameters
                    .into_iter()
                    .map(|index| (index, progress.clone())),
            )?,
            half: CallHalf::Output,
        };
        let mut plan = CallPlan::calls(Key::of(&()), vec![output], Some(0));
        plan.ticks = ticks;
        Ok(plan)
    }
}

/// In a step, the ticks due by `now_in_nanoseconds`, each a call of the
/// callee's step half giving its `clock_parameters` the tick's clock; and the
/// schedule after them, which it keeps.
fn plan_ticks(
    fixed_rate: &FixedRate,
    ctx: &mut PlanContext<'_>,
    pins: &[PlannedArgument],
    clock_parameters: &[(usize, ClockRole)],
    now_in_nanoseconds: i64,
) -> Result<(Vec<PlannedCall>, Option<TickSchedule>)> {
    let jumped = ctx.resolve(&fixed_rate.time_jump)?.triggered();
    let (clocks, next) =
        fixed_rate
            .rate
            .ticks_due(ctx.tick_schedule()?, now_in_nanoseconds, jumped, ctx.mode());
    ctx.set_tick_schedule(next)?;
    let ticks = clocks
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
        .collect::<Result<_>>()?;
    Ok((ticks, Some(next)))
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
            // The schedule its plan reads moves only with its current time
            // and its jump, which key it already, and reaches its output
            // call's key through the tick progress it gives.
            reads_state: false,
            plan_changes_state: |op| op.fixed_rate.is_some(),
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
                placed_by: Some(AuthoredId(node)),
                fixed_rate: None,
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
}
