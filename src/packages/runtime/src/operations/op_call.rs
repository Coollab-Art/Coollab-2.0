use crate::clock::Clock;
use crate::jobs::ModeKind;
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::ClockRole;
use slots::prelude::{DurationValue, NormalizedValue, TimePointValue, Value};
use std::num::NonZeroU32;
use std::time::Duration;

/// A node the user placed, by an identity that survives every edit: what a
/// call keeps its state under across a recompile (`CallPath`). Opaque - the
/// app derives it from its own node identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AuthoredId(pub u64);

/// Calls `function` with its arguments, each read from a pin: a scene placed
/// in a graph, whose code is a function of the module rather than pasted into
/// its caller. Its output is the callee's, which the callee keeps: a call
/// is never published itself (`FunctionAnalysis`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpCall {
    pub label: Option<String>,
    pub function: FunctionId,
    /// One per parameter of `function`, in its order.
    pub arguments: Vec<UntypedInputPin>,
    /// The node that placed it, if one did: what its callee's state is kept
    /// under. Part of the function holding it, so two scenes of identical
    /// code placing calls by two different nodes stay two functions, but not
    /// of its configuration's key (`229-State Across Recompiles.md`).
    pub placed_by: Option<AuthoredId>,
    /// `None` steps its callee once per step of its caller.
    #[input_pins]
    pub fixed_rate: Option<FixedRate>,
}

/// How often a call steps its callee.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UpdateRate {
    /// Once per step of its caller.
    #[default]
    EveryFrame,
    /// Once per `period` of its caller's clock (`FixedRate`).
    Fixed {
        period: Duration,
        max_ticks_per_frame: Option<NonZeroU32>,
    },
}

impl UpdateRate {
    /// `hertz` ticks per second, at most 4 per live frame: a guess, until
    /// measured.
    pub fn fixed_at(hertz: f64) -> Result<Self> {
        let period = Duration::try_from_secs_f64(1.0 / hertz)
            .ok()
            .filter(|period| !period.is_zero())
            .with_context(|| format!("an update rate of {hertz} Hz"))
            .fix("give a rate above 0 Hz")?;
        Ok(Self::Fixed {
            period,
            max_ticks_per_frame: NonZeroU32::new(4),
        })
    }
}

/// A call stepping its callee at a rate of its own: each frame, the ticks
/// due on its caller's clock, each a step of its callee's step half on the
/// tick's clock, then its output on the frame's (`250-Clock Roles.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct FixedRate {
    /// Between two ticks: one over the rate.
    pub period: Duration,
    /// How many ticks a live frame runs at most, falling behind past it -
    /// time slows - rather than taking ever longer; `None` runs every tick
    /// due. Every tick due runs when awaited (exports, tests).
    pub max_ticks_per_frame: Option<NonZeroU32>,
    /// The caller's clock, which the ticks are scheduled on.
    pub current_time: InputPin<DtyTimePoint>,
    pub time_jump: InputPin<DtyEvent>,
    /// The callee's parameters playing a part of the clock, by index: its
    /// ticks give them the tick's clock, its output the frame's (the pin's).
    pub clock_parameters: Vec<(usize, ClockRole)>,
    /// The callee's parameters playing `tick_progress`, which the call gives.
    pub tick_progress_parameters: Vec<usize>,
}

/// When a fixed-rate call ticks next, kept by the simulation under the
/// call's path and position, carried over a recompile.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TickSchedule {
    /// When the next tick falls, on the caller's clock.
    next_tick_in_nanoseconds: i64,
    /// How many ticks ran: the next one's frame index.
    ticks: i64,
}

impl FixedRate {
    /// The ticks due by `now`, each its clock, and the schedule after them:
    /// the first one at `now` when there is none yet, or after a jump. Past
    /// `cap`, the ticks still due are dropped: the call falls behind.
    fn ticks_due(
        &self,
        schedule: Option<TickSchedule>,
        now: i64,
        jumped: bool,
        cap: Option<u32>,
    ) -> (Vec<Clock>, TickSchedule) {
        let period = DurationValue::from_duration(self.period).0.max(1);
        let frame_rate_in_hertz = 1.0 / self.period.as_secs_f64();
        let mut schedule = match schedule {
            Some(schedule) if !jumped => schedule,
            _ => TickSchedule {
                next_tick_in_nanoseconds: now,
                ticks: 0,
            },
        };
        let mut ticks = Vec::new();
        while schedule.next_tick_in_nanoseconds <= now
            && cap.is_none_or(|cap| ticks.len() < cap as usize)
        {
            let first = schedule.ticks == 0;
            ticks.push(Clock {
                current_time_in_nanoseconds: schedule.next_tick_in_nanoseconds,
                frame_delta: if first { Duration::ZERO } else { self.period },
                frame_index: schedule.ticks,
                frame_rate_in_hertz,
                time_jump: jumped && ticks.is_empty(),
            });
            schedule.next_tick_in_nanoseconds += period;
            schedule.ticks += 1;
        }
        // The ticks dropped: the next one falls now, already due, and the
        // frame shows the last one fully advanced.
        if schedule.next_tick_in_nanoseconds <= now {
            schedule.next_tick_in_nanoseconds = now;
        }
        (ticks, schedule)
    }

    /// How far between its last tick and its next one `now` falls, in
    /// [0, 1]: fully advanced before any tick.
    fn tick_progress(&self, schedule: Option<TickSchedule>, now: i64) -> f64 {
        let Some(schedule) = schedule else {
            return Clock::TICK_PROGRESS.0;
        };
        let period = DurationValue::from_duration(self.period).0.max(1);
        let last_tick = schedule.next_tick_in_nanoseconds - period;
        ((now - last_tick) as f64 / period as f64).clamp(0.0, 1.0)
    }
}

impl OpCall {
    /// The callee index of the function it runs, its only one.
    pub(crate) const FUNCTION_CALLEE: usize = 0;

    /// Not the node placing it: two placements of a scene with the same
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
        let Some(rate) = &self.fixed_rate else {
            return Ok(CallPlan::calls(
                Key::of(&()),
                vec![PlannedCall::whole(Self::FUNCTION_CALLEE, pins)],
                Some(0),
            ));
        };
        let TimePointValue(now) = ctx.resolve(&rate.current_time)?;
        let mut schedule = ctx.tick_schedule();
        let mut ticks = Vec::new();
        if ctx.pull_kind() == PullKind::Step {
            let jumped = ctx.resolve(&rate.time_jump)?.triggered();
            let cap = match ctx.mode() {
                ModeKind::Live => rate.max_ticks_per_frame.map(NonZeroU32::get),
                ModeKind::Await => None,
            };
            let (clocks, next) = rate.ticks_due(schedule, now, jumped, cap);
            ctx.set_tick_schedule(next)?;
            schedule = Some(next);
            ticks = clocks
                .iter()
                .map(|clock| PlannedCall {
                    callee: Self::FUNCTION_CALLEE,
                    arguments: with_given(&pins, rate.clock_parameters.iter().map(
                        |&(index, role)| (index, clock.value_of(role)),
                    )),
                    half: CallHalf::Step,
                })
                .collect();
        }
        let progress = Value::Normalized(NormalizedValue(rate.tick_progress(schedule, now)));
        let output = PlannedCall {
            callee: Self::FUNCTION_CALLEE,
            arguments: with_given(
                &pins,
                rate.tick_progress_parameters
                    .iter()
                    .map(|&index| (index, progress.clone())),
            ),
            half: CallHalf::Output,
        };
        let mut plan = CallPlan::calls(Key::of(&()), vec![output], Some(0));
        plan.ticks = ticks;
        Ok(plan)
    }
}

/// `pins`, but for the arguments `given` by index, each its value.
fn with_given(
    pins: &[PlannedArgument],
    given: impl IntoIterator<Item = (usize, Value)>,
) -> Vec<PlannedArgument> {
    let mut arguments = pins.to_vec();
    for (index, value) in given {
        if let Some(argument) = arguments.get_mut(index) {
            *argument = PlannedArgument::Data(KeyedData {
                key: Key::of(&value),
                data: Data::Value(value),
            });
        }
    }
    arguments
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
            reads_state: false,
            changes_state: |op| op.fixed_rate.is_some(),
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
    /// placing it by two different nodes are two functions: each keeps its
    /// calls' states under its own nodes.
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
    fn ten_hertz() -> FixedRate {
        FixedRate {
            period: Duration::from_nanos(PERIOD_IN_NANOSECONDS as u64),
            max_ticks_per_frame: None,
            current_time: InputPin::new(Operand::Parameter(0)),
            time_jump: InputPin::new(Operand::Parameter(1)),
            clock_parameters: vec![],
            tick_progress_parameters: vec![],
        }
    }

    fn schedule(next_tick_in_nanoseconds: i64, ticks: i64) -> Option<TickSchedule> {
        Some(TickSchedule {
            next_tick_in_nanoseconds,
            ticks,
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
        let (ticks, next) = ten_hertz().ticks_due(None, 5, false, None);
        assert_eq!(times(&ticks), [5]);
        assert_eq!((ticks[0].frame_index, ticks[0].frame_delta), (0, Duration::ZERO));
        assert_eq!(next.next_tick_in_nanoseconds, 5 + PERIOD_IN_NANOSECONDS);
    }

    /// Between two ticks, a frame runs none; past several, it runs each, a
    /// period apart.
    #[test]
    fn a_frame_runs_the_ticks_due_by_its_time() {
        let rate = ten_hertz();
        let (ticks, _) = rate.ticks_due(schedule(100_000_000, 1), 50_000_000, false, None);
        assert!(ticks.is_empty());
        let (ticks, next) = rate.ticks_due(schedule(100_000_000, 1), 250_000_000, false, None);
        assert_eq!(times(&ticks), [100_000_000, 200_000_000]);
        assert_eq!(
            ticks.iter().map(|tick| tick.frame_index).collect::<Vec<_>>(),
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
        let (ticks, next) = rate.ticks_due(schedule(100_000_000, 1), now, false, Some(4));
        assert_eq!(ticks.len(), 4);
        assert_eq!(next.next_tick_in_nanoseconds, now);
        assert_eq!(rate.tick_progress(Some(next), now), 1.0);
    }

    /// A jump starts the ticks again at its time, the first one telling it.
    #[test]
    fn a_jump_ticks_again_from_its_time() {
        let (ticks, _) = ten_hertz().ticks_due(schedule(600_000_000, 6), 300_000_000, true, None);
        assert_eq!(times(&ticks), [300_000_000]);
        assert!(ticks[0].time_jump);
        assert_eq!(ticks[0].frame_index, 0);
    }

    #[test]
    fn the_tick_progress_is_how_far_the_frame_falls_between_two_ticks() {
        let rate = ten_hertz();
        assert_eq!(rate.tick_progress(schedule(200_000_000, 2), 150_000_000), 0.5);
        assert_eq!(rate.tick_progress(None, 150_000_000), 1.0);
    }
}
