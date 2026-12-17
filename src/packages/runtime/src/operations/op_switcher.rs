// See `54-Switcher Node.md` and `180-Switcher Selector and Transitions.md`

use crate::AuthoredId;
use crate::Clock;
use crate::UiNodePath;
use crate::graph::PullKind;
use crate::prelude::*;
use slots::InheritedRole;
use slots::prelude::*;
use std::time::Duration;

/// One layer of a Switcher: it shows the clip of the column its selection names, each clip a
/// scene it calls on a clock of its own, crossfading through its transition on a switch. Only
/// what it shows runs, but a clip kept running while hidden steps too.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSwitcher {
    /// Its identity across recompiles, the layer placing it: what its state, and its clips'
    /// calls, are kept under (`CallingOp::Placed`). Not part of its configuration's key, as a
    /// call's site is not.
    #[not_keyed]
    pub call_site: Option<UiNodePath>,
    /// The option naming the column whose clip to show, by its label (`SwitcherColumn::label`).
    /// One naming no column, as a removed column's, or a value of no label shows nothing, fading
    /// the shown clip out; one naming an empty cell keeps what it shows.
    pub selection: InputPin<DtyEnum>,
    pub columns: Vec<SwitcherColumn>,
    #[input_pins]
    pub clips: Vec<Clip>,
    /// `None` cuts.
    #[input_pins]
    pub transition: Option<Transition>,
    /// What it shows while no clip is: a transparent image, the size of what it renders.
    #[callee]
    pub transparent_fill: DataFunctionId,
    /// The clock it receives, which each clip's clock is derived from.
    #[input_pins]
    pub clock: ReceivedClock,
    /// Its role pins, and which of them each body reads, its bodies indexed as `clips`, then
    /// the transition, then `transparent_fill`. A clip's clock roles are given its own clock
    /// instead.
    #[input_pins]
    pub roles: ForwardedRoles,
}

/// One clip of a switcher.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct Clip {
    /// What its call is kept under (`CallIndex::Keyed`), unique among its switcher's clips:
    /// its clock and its scene's state follow it as clips are added, removed or moved.
    pub key: Key,
    /// A generator of a `Color` image.
    #[callee]
    pub scene: DataFunctionId,
    pub while_hidden: WhileHidden,
}

/// A column of a switcher.
#[derive(Debug, Clone, Hash)]
pub struct SwitcherColumn {
    /// What the column it shows is kept and published by (`SwitcherState`, `ShownColumns`):
    /// moving or removing another column, which recompiles it, leaves it showing this one.
    pub id: AuthoredId,
    /// The label of the selection's option naming it, which its scene's format decides.
    pub label: String,
    /// Its clip, by its index in `clips`; `None` for an empty cell.
    pub clip: Option<usize>,
}

/// A crossfade and how long one lasts, which only mean something together.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct Transition {
    /// `(outgoing image, incoming image, progress) -> image`.
    #[callee]
    pub function: DataFunctionId,
    pub duration: InputPin<DtyDuration>,
}

/// The parts of the clock a switcher receives that its clips' clocks are derived from.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct ReceivedClock {
    pub current_time: InputPin<DtyTimePoint>,
    pub frame_delta: InputPin<DtyDuration>,
    pub frame_rate: InputPin<DtyFrequency>,
    pub time_jump: InputPin<DtyEvent>,
}

/// What a clip does while its layer shows another, set per clip or by its Switcher's default.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
#[serde(rename_all = "snake_case")]
pub enum WhileHidden {
    /// Its time pauses, and goes on from where it left on its return.
    #[default]
    Resume,
    /// It starts again on its return as if freshly placed: its clock at 0, telling it of the jump,
    /// and the states of its scene and of all it calls seeded again
    /// (`SimulationState::restart_call`).
    Restart,
    /// Its time goes on, its scene not stepped: it returns at the time it would have reached,
    /// its state as it left it, told of the jump.
    ContinueTime,
    /// Its scene steps on, its image never made: it returns exactly where it would have been.
    KeepRunning,
}

impl WhileHidden {
    /// What the user reads it as.
    pub fn label(self) -> &'static str {
        match self {
            WhileHidden::Resume => "Resume",
            WhileHidden::Restart => "Restart",
            WhileHidden::ContinueTime => "Continue time",
            WhileHidden::KeepRunning => "Keep running",
        }
    }

    /// What it does, as the user reads it on hovering its choice.
    pub fn description(self) -> &'static str {
        match self {
            WhileHidden::Resume => {
                "The clip pauses while hidden, and picks up where it left off when shown again."
            }
            WhileHidden::Restart => {
                "The clip starts over each time it is shown, as if just placed: its time back at 0, its trails and particles emptied."
            }
            WhileHidden::ContinueTime => {
                "The clip's time keeps going while it is hidden, but nothing of it runs, so it costs nothing. When shown again it is at the time it would have reached, while what it builds up over time (trails, particles) is as it left it."
            }
            WhileHidden::KeepRunning => {
                "The clip keeps running while hidden, so it is always up to date when shown, trails and particles included. It costs as much as a visible clip: several clips kept running can hurt performance."
            }
        }
    }

    /// Whether a hidden clip still costs as much as a shown one, which the user is warned of.
    pub fn costs_while_hidden(self) -> bool {
        match self {
            WhileHidden::Resume | WhileHidden::Restart | WhileHidden::ContinueTime => false,
            WhileHidden::KeepRunning => true,
        }
    }
}

/// What the clip `from` fades out from while a crossfade runs, and for how long it has run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Crossfade {
    /// The column fading out; `None` fading in from nothing.
    from: Option<AuthoredId>,
    elapsed: Duration,
}

/// What a switcher keeps between frames, under its call path and its site
/// (`SimulationState::switchers`): the column it shows, and the crossfade under way. By column
/// rather than by clip, so a recompile adding a clip keeps showing the same cell, and by the
/// column's id rather than its place, so one moving or removing another column keeps it too.
#[derive(Debug, Clone, Default)]
pub(crate) struct SwitcherState {
    /// `None` showing nothing.
    shown: Option<AuthoredId>,
    crossfade: Option<Crossfade>,
    /// The generation whose step advanced it: a step resumed after a pending job is the same
    /// step, and must not advance it twice.
    advanced_in: Option<u64>,
}

impl SwitcherState {
    /// What a recompiled switcher at the same place, of `columns`, keeps: what it shows, and
    /// the crossfade, where their columns still are. Destructured, so a new field says whether
    /// it is carried over.
    pub(crate) fn carried_over(self, columns: &[SwitcherColumn]) -> Self {
        let Self {
            shown,
            crossfade,
            advanced_in: _,
        } = self;
        let kept = |column: Option<AuthoredId>| {
            column.filter(|column| columns.iter().any(|known| known.id == *column))
        };
        Self {
            shown: kept(shown),
            crossfade: crossfade.map(|crossfade| Crossfade {
                from: kept(crossfade.from),
                ..crossfade
            }),
            advanced_in: None,
        }
    }

    /// The column it shows, and the one fading out while a crossfade runs.
    pub(crate) fn shown(&self) -> ShownColumns {
        ShownColumns {
            current: self.shown,
            outgoing: self.crossfade.and_then(|crossfade| crossfade.from),
        }
    }
}

/// What a switcher shows (`Simulation::switchers_shown`), by its columns' ids
/// (`SwitcherColumn::id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShownColumns {
    /// The column it shows; `None` showing nothing.
    pub current: Option<AuthoredId>,
    /// The column fading out while a crossfade runs.
    pub outgoing: Option<AuthoredId>,
}

/// The clock of one clip, kept with its call (`CallSteps`): where its time is, and whether its
/// last step showed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ClipClock {
    clock: Clock,
    shown_last_step: bool,
    /// It was hidden in a mode telling it of the jump on its return.
    jumps_on_return: bool,
}

impl ClipClock {
    /// The clock of a clip one step on from `previous`, hidden as `mode` says: `None` for one
    /// never shown yet. Its step index never goes back.
    fn advanced(
        previous: Option<ClipClock>,
        mode: WhileHidden,
        is_shown: bool,
        frame: &ReceivedFrame,
    ) -> Option<ClipClock> {
        let Some(previous) = previous else {
            return is_shown.then(|| ClipClock {
                clock: Clock::starting_at(0, frame.frame_rate_in_hertz),
                shown_last_step: true,
                jumps_on_return: false,
            });
        };
        // Before a received jump: a clip restarting starts at 0 whatever time it receives.
        if Self::restarts(Some(previous), mode, is_shown) {
            return Some(ClipClock {
                clock: Clock {
                    step_index: previous.clock.step_index + 1,
                    time_jump: true,
                    ..Clock::starting_at(0, frame.frame_rate_in_hertz)
                },
                shown_last_step: true,
                jumps_on_return: false,
            });
        }
        let with_rate = |clock: Clock| Clock {
            frame_rate_in_hertz: frame.frame_rate_in_hertz,
            ..clock
        };
        if frame.time_jump {
            // A hidden clip its switcher does not step learns of the jump on its return.
            let stepped = is_shown || mode == WhileHidden::KeepRunning;
            return Some(ClipClock {
                clock: with_rate(previous.clock.jump_to(frame.current_time_in_nanoseconds)),
                shown_last_step: is_shown,
                jumps_on_return: !stepped || previous.jumps_on_return,
            });
        }
        let next = || with_rate(previous.clock.next(frame.frame_delta));
        Some(if is_shown {
            let returns = !previous.shown_last_step;
            ClipClock {
                clock: Clock {
                    time_jump: returns && previous.jumps_on_return,
                    ..next()
                },
                shown_last_step: true,
                jumps_on_return: false,
            }
        } else {
            match mode {
                WhileHidden::Resume | WhileHidden::Restart => ClipClock {
                    shown_last_step: false,
                    ..previous
                },
                WhileHidden::ContinueTime => ClipClock {
                    clock: next(),
                    shown_last_step: false,
                    jumps_on_return: true,
                },
                WhileHidden::KeepRunning => ClipClock {
                    clock: next(),
                    shown_last_step: false,
                    jumps_on_return: false,
                },
            }
        })
    }

    /// Whether a clip whose clock was `previous`, hidden as `mode` says, restarts this step: shown
    /// again after being hidden, in `WhileHidden::Restart`.
    fn restarts(previous: Option<ClipClock>, mode: WhileHidden, is_shown: bool) -> bool {
        mode == WhileHidden::Restart
            && is_shown
            && previous.is_some_and(|previous| !previous.shown_last_step)
    }
}

/// The frame a switcher receives.
#[derive(Debug, Clone, Copy)]
struct ReceivedFrame {
    current_time_in_nanoseconds: i64,
    frame_delta: Duration,
    frame_rate_in_hertz: f64,
    time_jump: bool,
}

/// One of a switcher's callees.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SwitcherCallee {
    /// The clip at this index in `clips`.
    Clip(usize),
    Transition,
    TransparentFill,
}

impl SwitcherCallee {
    /// Its body in `switcher`'s `roles`: the clips', then the transition's, then
    /// `transparent_fill`'s.
    fn body(self, switcher: &OpSwitcher) -> usize {
        let clips = switcher.clips.len();
        match self {
            SwitcherCallee::Clip(clip) => clip,
            SwitcherCallee::Transition => clips,
            SwitcherCallee::TransparentFill => clips + usize::from(switcher.transition.is_some()),
        }
    }

    /// Its call, as `OpSwitcher::callees` lists them.
    fn call(self, switcher: &OpSwitcher) -> Result<CallIndex> {
        Ok(match self {
            SwitcherCallee::Clip(clip) => {
                let clip = (switcher.clips.get(clip))
                    .with_internal_context(|| format!("no clip {clip}"))?;
                CallIndex::Keyed(clip.key)
            }
            SwitcherCallee::Transition => CallIndex::Fixed(0),
            SwitcherCallee::TransparentFill => {
                CallIndex::Fixed(usize::from(switcher.transition.is_some()))
            }
        })
    }
}

impl OpSwitcher {
    /// The function each call runs: the transition, then `transparent_fill`, by position; the
    /// clips' scenes by their keys.
    fn callees(&self) -> Callees {
        let transition = (self.transition.as_ref()).map(|transition| transition.function);
        Callees::Keyed {
            fixed: transition
                .into_iter()
                .chain([self.transparent_fill])
                .collect(),
            keyed: (self.clips.iter())
                .map(|clip| (clip.key, clip.scene))
                .collect(),
        }
    }

    /// Whether it steps a hidden clip (`WhileHidden::KeepRunning`), which it then plans as
    /// steps of that clip's callee.
    fn keeps_a_clip_running(&self) -> bool {
        (self.clips.iter()).any(|clip| clip.while_hidden == WhileHidden::KeepRunning)
    }

    /// The column `selection` names; `None` for no column.
    fn requested(&self, selection: &EnumValue) -> Option<AuthoredId> {
        let label = selection.as_str()?;
        let column = self.columns.iter().find(|column| column.label == label)?;
        Some(column.id)
    }

    /// The column it shows after `requested`, from `shown`: an empty cell keeps it, no column
    /// shows nothing.
    fn column_to_show(
        &self,
        requested: Option<AuthoredId>,
        shown: Option<AuthoredId>,
    ) -> Option<AuthoredId> {
        let column = (self.columns.iter()).find(|column| Some(column.id) == requested)?;
        match column.clip {
            Some(_) => Some(column.id),
            None => shown,
        }
    }

    /// The clip `state` shows, and the one fading out while a crossfade runs, by their indices
    /// in `clips`.
    fn shown_clips(&self, state: &SwitcherState) -> (Option<usize>, Option<usize>) {
        let clip_of = |column: Option<AuthoredId>| {
            let column = column?;
            (self.columns.iter()).find(|known| known.id == column)?.clip
        };
        let ShownColumns { current, outgoing } = state.shown();
        (clip_of(current), clip_of(outgoing))
    }

    /// `state` one step on: the clip `requested` shows, a crossfade starting on a switch where
    /// it has a transition lasting more than nothing, the crossfade under way moved by the
    /// frame's delta, and ended once its duration has passed.
    fn advanced(
        &self,
        state: &SwitcherState,
        requested: Option<AuthoredId>,
        frame: &ReceivedFrame,
        crossfade_duration: Option<Duration>,
    ) -> SwitcherState {
        let shown = self.column_to_show(requested, state.shown);
        let crossfade = if shown != state.shown {
            crossfade_duration
                .filter(|duration| !duration.is_zero())
                .map(|_| Crossfade {
                    from: state.shown,
                    elapsed: Duration::ZERO,
                })
        } else {
            state.crossfade.and_then(|crossfade| {
                let elapsed = crossfade.elapsed + frame.frame_delta;
                (crossfade_duration.is_some_and(|duration| elapsed < duration)).then_some(
                    Crossfade {
                        elapsed,
                        ..crossfade
                    },
                )
            })
        };
        SwitcherState {
            shown,
            crossfade,
            advanced_in: state.advanced_in,
        }
    }

    /// The frame its clock pins give.
    fn received_frame(&self, ctx: &PlanContext<'_>) -> Result<ReceivedFrame> {
        Ok(ReceivedFrame {
            current_time_in_nanoseconds: ctx.resolve(&self.clock.current_time)?.0,
            frame_delta: ctx
                .resolve(&self.clock.frame_delta)?
                .try_to_duration()
                .context("the frame delta a Switcher received")?,
            frame_rate_in_hertz: ctx.resolve(&self.clock.frame_rate)?.0,
            time_jump: ctx.resolve(&self.clock.time_jump)?.triggered(),
        })
    }

    /// How long a crossfade lasts; `None` without a transition. A user error for a negative
    /// duration, which a layer's domain keeps its value out of
    /// (`compiler::ir::transition_duration_default`).
    fn crossfade_duration(&self, ctx: &PlanContext<'_>) -> Result<Option<Duration>> {
        let Some(transition) = &self.transition else {
            return Ok(None);
        };
        let duration = (ctx.resolve(&transition.duration)?)
            .try_to_duration()
            .context("the duration of a Switcher's transition")?;
        Ok(Some(duration))
    }

    /// The arguments of the call of `callee`: its role pins, its clock roles given `clock` for a
    /// clip.
    fn arguments_of(
        &self,
        ctx: &PlanContext<'_>,
        callee: SwitcherCallee,
        clock: Option<&Clock>,
    ) -> Result<Vec<PlannedArgument>> {
        let pins: Vec<PlannedArgument> = self.roles.arguments_of(callee.body(self), 0)?.collect();
        let Some(clock) = clock else {
            return Ok(pins);
        };
        let mut arguments = pins;
        for (&index, parameter) in ctx.callee_parameters(callee.call(self)?)? {
            if let Some(InheritedRole::Clock(role)) = parameter.inherited_role() {
                let argument = arguments
                    .get_mut(index)
                    .with_internal_context(|| format!("a clip's call has no argument {index}"))?;
                *argument = PlannedArgument::Data(KeyedData::of_value(clock.value_of(*role)));
            }
        }
        Ok(arguments)
    }

    /// The clips it shows this pull, and its transition while one runs; in a step, the steps of
    /// the hidden clips kept running. A step decides them, and the clips' clocks, before the
    /// switcher is keyed, so a render after it plans the same calls.
    fn plan(&self, ctx: &mut PlanContext<'_>) -> Result<CallPlan> {
        let mut state = ctx.switcher_state().cloned().unwrap_or_default();
        let crossfade_duration = self.crossfade_duration(ctx)?;
        // The clips' clocks, by their indices in `clips`: a step advances every clip's, a render
        // reads those of the clips it shows.
        let mut clocks: Vec<Option<ClipClock>> = vec![None; self.clips.len()];
        let mut stepped_hidden = Vec::new();
        let advances =
            ctx.pull_kind() == PullKind::Step && state.advanced_in != Some(ctx.step_generation());
        if advances {
            stepped_hidden =
                self.advance_on_step(ctx, &mut state, &mut clocks, crossfade_duration)?;
        }
        let (shown, outgoing) = self.shown_clips(&state);
        if !advances {
            for clip in shown.into_iter().chain(outgoing) {
                let clock = ctx.clip_clock(SwitcherCallee::Clip(clip).call(self)?)?;
                *(clocks.get_mut(clip)).with_internal_context(|| format!("no clip {clip}"))? =
                    clock;
            }
        }
        // A render reads the clocks its step left, a jump told to that step alone.
        let held = |clip: usize| {
            let clock = clocks.get(clip).copied().flatten()?.clock;
            Some(match ctx.pull_kind() {
                PullKind::Step => clock,
                PullKind::Render => clock.held(),
            })
        };
        let call_of = |ctx: &PlanContext<'_>, clip: Option<usize>| -> Result<PlannedCall> {
            let (callee, clock) = match clip {
                Some(clip) => (SwitcherCallee::Clip(clip), held(clip)),
                None => (SwitcherCallee::TransparentFill, None),
            };
            let arguments = self.arguments_of(ctx, callee, clock.as_ref())?;
            Ok(PlannedCall::whole(callee.call(self)?, arguments))
        };
        let mut calls = vec![call_of(ctx, shown)?];
        let mut output = 0;
        let progress = match (state.crossfade, crossfade_duration) {
            (Some(crossfade), Some(duration)) => {
                Some(crossfade.elapsed.as_secs_f64() / duration.as_secs_f64())
            }
            _ => None,
        };
        if let Some(progress) = progress {
            calls.push(call_of(ctx, outgoing)?);
            output = calls.len();
            let transition = SwitcherCallee::Transition;
            let mut arguments = vec![
                PlannedArgument::OutputOf { call: 1, output: 0 },
                PlannedArgument::OutputOf { call: 0, output: 0 },
                PlannedArgument::Data(KeyedData::of_value(Value::Number(NumberValue(progress)))),
            ];
            arguments.extend(self.arguments_of(ctx, transition, None)?);
            calls.push(PlannedCall::whole(transition.call(self)?, arguments));
        }
        let callee_steps = (stepped_hidden.into_iter())
            .map(|clip| {
                let callee = SwitcherCallee::Clip(clip);
                Ok(PlannedCall {
                    callee: callee.call(self)?,
                    arguments: self.arguments_of(ctx, callee, held(clip).as_ref())?,
                    half: CallHalf::StepHalf,
                })
            })
            .collect::<Result<_>>()?;
        // The clocks reach the calls as arguments, keyed by their values; the choice says
        // which clips they are.
        let choice = Key::of(&(shown, progress.map(|_| outgoing)));
        Ok(CallPlan {
            callee_steps,
            ..CallPlan::calls(choice, calls, Some(output))
        })
    }

    /// Moves `state` and every clip's clock one step on, from the selection and the frame it
    /// receives, into `clocks` and the simulation's state. Returns the hidden clips kept
    /// running, which this step steps.
    fn advance_on_step(
        &self,
        ctx: &mut PlanContext<'_>,
        state: &mut SwitcherState,
        clocks: &mut [Option<ClipClock>],
        crossfade_duration: Option<Duration>,
    ) -> Result<Vec<usize>> {
        // A switcher's first step shows what it selects at once: a fade in from nothing each time
        // a project opens would only be in the way.
        let first_step = ctx.switcher_state().is_none();
        let frame = self.received_frame(ctx)?;
        let requested = self.requested(&ctx.resolve(&self.selection)?);
        let fade = crossfade_duration.filter(|_| !first_step);
        *state = self.advanced(state, requested, &frame, fade);
        state.advanced_in = Some(ctx.step_generation());
        let (shown, outgoing) = self.shown_clips(state);
        let showing: Vec<usize> = shown.into_iter().chain(outgoing).collect();
        let mut stepped_hidden = Vec::new();
        for (index, (clip, clock)) in self.clips.iter().zip(clocks.iter_mut()).enumerate() {
            let call = SwitcherCallee::Clip(index).call(self)?;
            let previous = ctx.clip_clock(call)?;
            let is_shown = showing.contains(&index);
            if ClipClock::restarts(previous, clip.while_hidden, is_shown) {
                ctx.restart_clip(call)?;
            }
            *clock = ClipClock::advanced(previous, clip.while_hidden, is_shown, &frame);
            let Some(advanced) = *clock else { continue };
            // A hidden clip's clock left as it was is not written again.
            if previous != Some(advanced) {
                ctx.set_clip_clock(call, advanced)?;
            }
            if !is_shown && clip.while_hidden == WhileHidden::KeepRunning {
                stepped_hidden.push(index);
            }
        }
        *ctx.change_switcher_state()? = state.clone();
        Ok(stepped_hidden)
    }
}

impl Execute for OpSwitcher {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Ok(ctx.make_output_call()?.into())
    }
}

impl OpTraits for OpSwitcher {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Plan(Planner {
            callees: |op, _| Ok(op.callees()),
            argument_pins: |op| op.roles.argument_pins(),
            // It gives each call its role arguments itself, a clip's clock its own.
            forwarded_roles: |_| None,
            reads_state: true,
            state_change: |op| {
                if op.keeps_a_clip_running() {
                    PlanStateChange::CalleeSteps
                } else {
                    PlanStateChange::SwitcherState
                }
            },
            plan: |op, ctx| op.plan(ctx),
        }),
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin<T>() -> InputPin<T> {
        InputPin::new(Operand::Parameter(0))
    }

    /// The id of the column at `place`.
    fn column(place: u64) -> AuthoredId {
        AuthoredId::new(3, place)
    }

    /// The label of the option naming the column at `place`.
    fn label(place: u64) -> String {
        format!("column {place}")
    }

    /// Two clips in columns 0 and 2, column 1 empty, and a transition: which functions they
    /// are does not matter.
    fn switcher(while_hidden: WhileHidden) -> OpSwitcher {
        let function = ExecutableBuilder::new()
            .add(DataFunctionCode::default())
            .unwrap();
        OpSwitcher {
            call_site: None,
            selection: pin(),
            columns: [Some(0), None, Some(1)]
                .into_iter()
                .zip(0..)
                .map(|(clip, place)| SwitcherColumn {
                    id: column(place),
                    label: label(place),
                    clip,
                })
                .collect(),
            clips: (0..2)
                .map(|clip| Clip {
                    key: Key::of(&clip),
                    scene: function,
                    while_hidden,
                })
                .collect(),
            transition: Some(Transition {
                function,
                duration: pin(),
            }),
            transparent_fill: function,
            clock: ReceivedClock {
                current_time: pin(),
                frame_delta: pin(),
                frame_rate: pin(),
                time_jump: pin(),
            },
            roles: ForwardedRoles::default(),
        }
    }

    /// The clocks of `switcher`'s clips one step on, `showing` the clips it shows.
    fn advanced_clocks(
        switcher: &OpSwitcher,
        clocks: &[Option<ClipClock>],
        showing: &[usize],
        frame: &ReceivedFrame,
    ) -> Vec<Option<ClipClock>> {
        (switcher.clips.iter().zip(clocks).enumerate())
            .map(|(index, (clip, clock))| {
                ClipClock::advanced(*clock, clip.while_hidden, showing.contains(&index), frame)
            })
            .collect()
    }

    /// What a switcher shows, by its columns' places.
    fn shown(current: Option<u64>, outgoing: Option<u64>) -> ShownColumns {
        ShownColumns {
            current: current.map(column),
            outgoing: outgoing.map(column),
        }
    }

    fn showing_column_0() -> SwitcherState {
        SwitcherState {
            shown: Some(column(0)),
            ..SwitcherState::default()
        }
    }

    const FRAME: ReceivedFrame = ReceivedFrame {
        current_time_in_nanoseconds: 10_000_000_000,
        frame_delta: Duration::from_millis(500),
        frame_rate_in_hertz: 2.0,
        time_jump: false,
    };

    const TWO_SECONDS: Option<Duration> = Some(Duration::from_secs(2));

    #[test]
    fn selecting_another_clip_starts_a_crossfade_from_the_shown_one() {
        let switcher = switcher(WhileHidden::Resume);
        let state = switcher.advanced(&showing_column_0(), Some(column(2)), &FRAME, TWO_SECONDS);
        assert_eq!(state.shown(), shown(Some(2), Some(0)));
    }

    /// Selecting an empty cell keeps what it shows: a pad mapped to nothing never blacks the
    /// output out.
    #[test]
    fn selecting_an_empty_cell_keeps_the_shown_clip() {
        let switcher = switcher(WhileHidden::Resume);
        let state = switcher.advanced(&showing_column_0(), Some(column(1)), &FRAME, TWO_SECONDS);
        assert_eq!(state.shown(), shown(Some(0), None));
    }

    /// Clearing a layer fades its clip out through its transition.
    #[test]
    fn selecting_nothing_fades_the_shown_clip_out() {
        let switcher = switcher(WhileHidden::Resume);
        let state = switcher.advanced(&showing_column_0(), None, &FRAME, TWO_SECONDS);
        assert_eq!(state.shown(), shown(None, Some(0)));
    }

    /// A selection names its column by its label, whatever int it holds; one naming no column,
    /// as a removed column's, or of no label names nothing.
    #[test]
    fn a_selection_names_the_column_of_its_label() {
        let switcher = switcher(WhileHidden::Resume);
        let stale = EnumOption {
            as_int: 0,
            as_string: label(2),
            shown_as: None,
        };
        assert_eq!(
            switcher.requested(&EnumValue::from_option(&stale)),
            Some(column(2))
        );
        for nothing in [
            EnumValue::label_only("None"),
            EnumValue::label_only(label(7)),
            EnumValue::from_int(1, &[]),
        ] {
            assert_eq!(switcher.requested(&nothing), None);
        }
    }

    /// A crossfade moves by the frame delta it receives, so it pauses with the root clock and
    /// survives a seek, and ends once its duration has passed.
    #[test]
    fn a_crossfade_moves_by_the_received_delta_and_ends_after_its_duration() {
        let switcher = switcher(WhileHidden::Resume);
        let mut state =
            switcher.advanced(&showing_column_0(), Some(column(2)), &FRAME, TWO_SECONDS);
        let paused = ReceivedFrame {
            frame_delta: Duration::ZERO,
            ..FRAME
        };
        state = switcher.advanced(&state, Some(column(2)), &paused, TWO_SECONDS);
        assert_eq!(state.crossfade.unwrap().elapsed, Duration::ZERO);
        for _ in 0..3 {
            state = switcher.advanced(&state, Some(column(2)), &FRAME, TWO_SECONDS);
        }
        assert_eq!(
            state.crossfade.unwrap().elapsed,
            Duration::from_millis(1500)
        );
        state = switcher.advanced(&state, Some(column(2)), &FRAME, TWO_SECONDS);
        assert_eq!(state.shown(), shown(Some(2), None));
    }

    /// The time of clip 0 after being shown for two frames, hidden for two, then shown again,
    /// and whether that frame tells it of a jump.
    fn time_after_hide_and_return(while_hidden: WhileHidden) -> (Duration, bool) {
        let switcher = switcher(while_hidden);
        let mut clocks = vec![None, None];
        for shown in [[0], [0], [1], [1], [0]] {
            clocks = advanced_clocks(&switcher, &clocks, &shown, &FRAME);
        }
        let clock = clocks[0].unwrap().clock;
        let time = Duration::from_nanos(u64::try_from(clock.current_time_in_nanoseconds).unwrap());
        (time, clock.time_jump)
    }

    #[test]
    fn a_resumed_clip_goes_on_from_where_it_left() {
        assert_eq!(
            time_after_hide_and_return(WhileHidden::Resume),
            (Duration::from_secs(1), false)
        );
    }

    #[test]
    fn a_restarted_clip_starts_again_at_0_told_of_the_jump() {
        assert_eq!(
            time_after_hide_and_return(WhileHidden::Restart),
            (Duration::ZERO, true)
        );
    }

    #[test]
    fn a_clip_whose_time_continues_returns_later_told_of_the_jump() {
        assert_eq!(
            time_after_hide_and_return(WhileHidden::ContinueTime),
            (Duration::from_secs(2), true)
        );
    }

    #[test]
    fn a_clip_kept_running_returns_later_with_no_jump() {
        assert_eq!(
            time_after_hide_and_return(WhileHidden::KeepRunning),
            (Duration::from_secs(2), false)
        );
    }

    /// A jump of the clock it receives - a seek, Reset time - moves every clip's clock to the
    /// received time, each told of the jump.
    #[test]
    fn a_received_jump_moves_every_clip_to_the_received_time() {
        let switcher = switcher(WhileHidden::Resume);
        let mut clocks = vec![None, None];
        for shown in [[0], [1]] {
            clocks = advanced_clocks(&switcher, &clocks, &shown, &FRAME);
        }
        let jump = ReceivedFrame {
            current_time_in_nanoseconds: 0,
            time_jump: true,
            ..FRAME
        };
        for clock in advanced_clocks(&switcher, &clocks, &[1], &jump) {
            let clock = clock.unwrap().clock;
            assert_eq!(
                (clock.current_time_in_nanoseconds, clock.time_jump),
                (0, true)
            );
        }
    }

    /// A hidden clip its switcher does not step is told of a received jump on its return, the
    /// frame of the jump never reaching it.
    #[test]
    fn a_clip_hidden_through_a_received_jump_is_told_of_it_on_its_return() {
        let switcher = switcher(WhileHidden::Resume);
        let jump = ReceivedFrame {
            time_jump: true,
            ..FRAME
        };
        let mut clocks = vec![None, None];
        for (shown, frame) in [([0], FRAME), ([1], jump), ([1], FRAME), ([0], FRAME)] {
            clocks = advanced_clocks(&switcher, &clocks, &shown, &frame);
        }
        assert!(clocks[0].unwrap().clock.time_jump);
    }

    /// A clip's step index counts on through a received jump and a restart, never back: a scene
    /// counting its steps would otherwise take a step it already took for a new one.
    #[test]
    fn a_clips_step_index_never_goes_back() {
        let switcher = switcher(WhileHidden::Restart);
        let jump = ReceivedFrame {
            current_time_in_nanoseconds: 0,
            time_jump: true,
            ..FRAME
        };
        let mut clocks = vec![None, None];
        let mut last_step_index = [i64::MIN; 2];
        // Clip 0 shown, hidden through a received jump, restarted on its return, then jumped
        // while shown.
        for (shown, frame) in [
            ([0], FRAME),
            ([0], FRAME),
            ([1], FRAME),
            ([1], jump),
            ([0], FRAME),
            ([0], jump),
        ] {
            clocks = advanced_clocks(&switcher, &clocks, &shown, &frame);
            for (clip, clock) in clocks.iter().enumerate() {
                let Some(clock) = clock else { continue };
                assert!(clock.clock.step_index >= last_step_index[clip]);
                last_step_index[clip] = clock.clock.step_index;
            }
        }
        assert_eq!(last_step_index[0], 4);
    }

    /// The root's speed reaches a clip through the delta it receives.
    #[test]
    fn a_clip_moves_by_the_delta_it_receives() {
        let switcher = switcher(WhileHidden::Resume);
        let twice_as_fast = ReceivedFrame {
            frame_delta: Duration::from_secs(1),
            ..FRAME
        };
        let mut clocks = vec![None, None];
        for _ in 0..3 {
            clocks = advanced_clocks(&switcher, &clocks, &[0], &twice_as_fast);
        }
        assert_eq!(
            clocks[0].unwrap().clock.current_time_in_nanoseconds,
            2_000_000_000
        );
    }
}
