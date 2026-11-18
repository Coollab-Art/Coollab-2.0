// See `54-Switcher Node.md` and `180-Switcher Selector and Transitions.md`

use crate::graph::PullKind;
use crate::prelude::*;
use slots::prelude::*;

/// See `54-Switcher Node.md`. Each scene is a function it calls; only the
/// active one runs, except while a transition is under way.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSwitcher {
    pub label: Option<String>,
    pub active_scene: InputPin<DtyInteger>,
    /// Whether Time/FrameIndex reset on scene change.
    pub reset_time_on_scene_change: InputPin<DtyBool>,
    /// Never empty: a switcher with no scene expands to a flat color.
    pub scenes: Vec<FunctionId>,
    /// `None` cuts.
    #[input_pins]
    pub transition: Option<Transition>,
    /// Its role pins, and which of them each callee reads, its callees
    /// indexed as `scenes` then the transition.
    #[input_pins]
    pub roles: ForwardedRoles,
}

/// A crossfade and what it takes to time one. They travel together because
/// neither pin means anything without a transition to run.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct Transition {
    /// `(outgoing image, incoming image, progress) -> image`.
    pub function: FunctionId,
    /// The clock progress is measured against.
    pub time: InputPin<DtyTime>,
    /// In seconds.
    pub duration: InputPin<DtyNumber>,
}

/// The transition's clock reading and duration, which only a switcher with a
/// transition reads.
#[derive(Debug, Clone, Copy)]
struct TransitionTiming {
    now_in_seconds: f64,
    duration_in_seconds: f64,
}

impl Transition {
    fn timing(&self, ctx: &PlanContext<'_>) -> Result<TransitionTiming> {
        Ok(TransitionTiming {
            now_in_seconds: ctx.resolve(&self.time)?.time_in_seconds_f64(),
            duration_in_seconds: ctx.resolve(&self.duration)?.0,
        })
    }
}

/// A switch in progress: which scene is fading out, and since when.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Crossfade {
    from_scene: usize,
    started_at_in_seconds: f64,
}

// HACK(Switcher) What a switcher remembers between frames, kept by the
// simulation under the switcher's call path until the PinSemantic redesign
// makes its clocks arguments of its calls (`222-Flat Module.md`).
#[derive(Debug, Default)]
pub(crate) struct SwitcherState {
    /// The scene the last step's plan selected.
    active_index: Option<usize>,
    /// The scene whose Time/FrameIndex the next step resets: set by a step's
    /// plan when it sees a new scene and the reset is asked for, hence the
    /// one-frame lag.
    pub(crate) reset_pending: Option<FunctionId>,
    crossfade: Option<Crossfade>,
}

impl SwitcherState {
    /// What a recompiled module's switcher at the same place keeps: the
    /// selection and the crossfade, not the reset asked for - the variables
    /// restart on a recompile, so it already happened, and the scene it
    /// names may be gone. Destructured, so a new field says whether it is
    /// carried over.
    pub(crate) fn carried_over(self) -> Self {
        let Self {
            active_index,
            reset_pending: _,
            crossfade,
        } = self;
        Self {
            active_index,
            reset_pending: None,
            crossfade,
        }
    }

    /// The scene the last step selected.
    #[cfg(test)]
    pub(crate) fn active_index(&self) -> Option<usize> {
        self.active_index
    }
}

/// What a switcher shows in a run: the scene selected, and while a
/// crossfade is under way, the scene fading out and how far along it is.
#[derive(Debug, Clone, Copy)]
struct ScenesShown {
    incoming: usize,
    /// The crossfade under way, started by this run if it switches, and how
    /// far along it is.
    crossfade: Option<(Crossfade, f64)>,
}

impl ScenesShown {
    /// The scene fading out and how far along the crossfade is.
    fn outgoing(&self) -> Option<(usize, f64)> {
        self.crossfade
            .map(|(crossfade, progress)| (crossfade.from_scene, progress))
    }
}

impl OpSwitcher {
    /// The transition's callee index, after the scenes', each at its index:
    /// each scene keeps its own state.
    fn transition_callee(&self) -> usize {
        self.scenes.len()
    }

    /// The function each callee runs: the scenes, then the transition
    /// (`transition_callee`).
    fn callee_functions(&self) -> Vec<FunctionId> {
        let transition = self
            .transition
            .as_ref()
            .map(|transition| transition.function);
        self.scenes.iter().copied().chain(transition).collect()
    }

    /// Wraps an out-of-range index rather than erroring: the selector is a live
    /// control (a MIDI pad, an OSC message), and a button with nothing mapped
    /// to it must not black the output out. See `54-Switcher Node.md`.
    fn wrap(&self, index: i64) -> usize {
        index.rem_euclid(self.scenes.len().max(1) as i64) as usize
    }

    /// The scenes a run of the switcher shows, from `state` and the
    /// selector's value: what its plan calls. Only a step starts a
    /// crossfade: a render between two steps shows the one the step left.
    fn scenes_shown(
        &self,
        state: Option<&SwitcherState>,
        pull: PullKind,
        selected: i64,
        timing: Option<TransitionTiming>,
    ) -> ScenesShown {
        let incoming = self.wrap(selected);
        let shown = state.and_then(|state| state.active_index);
        let mut crossfade = state.and_then(|state| state.crossfade);
        if pull == PullKind::Step
            && shown != Some(incoming)
            && let Some(started) = crossfade_on_switch(shown, timing)
        {
            crossfade = Some(started);
        }
        let crossfade = match (crossfade, timing) {
            (Some(crossfade), Some(timing)) => {
                progress(crossfade, timing).map(|progress| (crossfade, progress))
            }
            (Some(_), None) | (None, _) => None,
        };
        ScenesShown {
            incoming,
            crossfade,
        }
    }

    /// What a step keeps of `shown` for the next run: the scene it selected,
    /// the crossfade under way, the reset it asks for.
    fn remember_shown(&self, shown: ScenesShown, ctx: &mut PlanContext<'_>) -> Result<()> {
        let state = ctx.switcher_state();
        let switches = state.and_then(|state| state.active_index) != Some(shown.incoming);
        let crossfade_ended =
            shown.crossfade.is_none() && state.is_some_and(|state| state.crossfade.is_some());
        if switches {
            // Read here rather than where a step advances the clocks, before its
            // pull, which cannot see a pin - and needn't, since the reset it
            // performs is already a frame behind.
            // TODO(Switcher) one frame late: the incoming scene shows one frame at
            // the outgoing scene's time. The real fix is the variables rework -
            // see `Variable.md` and `Graph Warm-Up.md`.
            let BoolValue(reset_time) = ctx.resolve(&self.reset_time_on_scene_change)?;
            let scene = self.scenes.get(shown.incoming).copied();
            let state = ctx.change_switcher_state()?;
            state.active_index = Some(shown.incoming);
            state.crossfade = shown.crossfade.map(|(crossfade, _)| crossfade);
            state.reset_pending = if reset_time { scene } else { None };
        } else if crossfade_ended {
            ctx.change_switcher_state()?.crossfade = None;
        }
        Ok(())
    }

    /// The transition's progress, as the value it is called with.
    fn progress_argument(progress: f64) -> KeyedData {
        // The progress is keyed by its value, so the transition's ops run as
        // it moves and stop when it stops.
        let progress = Value::Number(NumberValue(progress));
        KeyedData {
            key: Key::of(&progress),
            data: Data::Value(progress),
        }
    }

    /// The scenes it shows this pull, and its transition while one runs: a
    /// step remembers them before the switcher is keyed, so a render after
    /// it plans the same calls.
    // HACK(Switcher) Planned from a state of its own until its PinSemantic
    // redesign makes the selection and the crossfade arguments of its calls.
    fn plan(&self, ctx: &mut PlanContext<'_>) -> Result<CallPlan> {
        if self.scenes.is_empty() {
            return Err(internal_error!(
                "a switcher with no scene reached the runtime, which its expansion makes a flat color"
            ));
        }
        let IntegerValue(selected) = ctx.resolve(&self.active_scene)?;
        let timing = match &self.transition {
            Some(transition) => Some(transition.timing(ctx)?),
            None => None,
        };
        let shown = self.scenes_shown(ctx.switcher_state(), ctx.pull_kind(), selected, timing);
        if ctx.pull_kind() == PullKind::Step {
            self.remember_shown(shown, ctx)?;
        }
        // Scenes are generators (no parent inputs).
        let scene = |index: usize| PlannedCall {
            callee: index,
            arguments: self.roles.arguments_of(index).collect(),
        };
        let mut calls = vec![scene(shown.incoming)];
        // What it shows: the scene selected, or the transition, which reads
        // the two scenes, while a crossfade runs.
        let mut output = 0;
        let outgoing = shown.outgoing();
        if let (Some((outgoing, progress)), Some(_)) = (outgoing, &self.transition) {
            calls.push(scene(outgoing));
            output = calls.len();
            calls.push(PlannedCall {
                callee: self.transition_callee(),
                // (from: the outgoing scene, to: the incoming one, progress).
                arguments: [
                    PlannedArgument::OutputOf(1),
                    PlannedArgument::OutputOf(0),
                    PlannedArgument::Data(Self::progress_argument(progress)),
                ]
                .into_iter()
                .chain(self.roles.arguments_of(self.transition_callee()))
                .collect(),
            });
        }
        // The progress keys the transition's output.
        let choice = Key::of(&(shown.incoming, outgoing.map(|(outgoing, _)| outgoing)));
        Ok(CallPlan::calls(choice, calls, Some(output)))
    }
}

/// The crossfade a switch starts, from the scene `shown` until then: none
/// without a transition to time, nor from nothing. The outgoing scene is the
/// last one selected, even if it was still fading in.
fn crossfade_on_switch(
    shown: Option<usize>,
    timing: Option<TransitionTiming>,
) -> Option<Crossfade> {
    Some(Crossfade {
        from_scene: shown?,
        started_at_in_seconds: timing?.now_in_seconds,
    })
}

/// How far along `crossfade` is, `None` once it is over.
fn progress(crossfade: Crossfade, timing: TransitionTiming) -> Option<f64> {
    // A zero duration is a cut the user asked for, not an error: it lands
    // past the end of the range checked below.
    let progress = if timing.duration_in_seconds > 0.0 {
        (timing.now_in_seconds - crossfade.started_at_in_seconds) / timing.duration_in_seconds
    } else {
        1.0
    };
    (0.0..1.0).contains(&progress).then_some(progress)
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
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        config_key: |op, _| Ok(Key::of(op)),
        keying: Keying::Plan(Planner {
            callees: |op, _| Ok(Callees::Fixed(op.callee_functions())),
            argument_pins: |op| op.roles.argument_pins(),
            reads_state: true,
            plan: |op, ctx| op.plan(ctx),
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin<T>() -> InputPin<T> {
        InputPin::new(Operand::Parameter(0))
    }

    /// Two scenes and a transition: which functions they are does not matter.
    fn switcher() -> OpSwitcher {
        let function = ModuleBuilder::new().add(Function::default()).unwrap();
        OpSwitcher {
            label: None,
            active_scene: pin(),
            reset_time_on_scene_change: pin(),
            scenes: vec![function, function],
            transition: Some(Transition {
                function,
                time: pin(),
                duration: pin(),
            }),
            roles: ForwardedRoles::default(),
        }
    }

    fn showing_scene_0() -> SwitcherState {
        SwitcherState {
            active_index: Some(0),
            ..SwitcherState::default()
        }
    }

    const AT_TEN_SECONDS: TransitionTiming = TransitionTiming {
        now_in_seconds: 10.0,
        duration_in_seconds: 2.0,
    };

    #[test]
    fn a_step_selecting_another_scene_starts_a_crossfade_from_the_shown_one() {
        let shown = switcher().scenes_shown(
            Some(&showing_scene_0()),
            PullKind::Step,
            1,
            Some(AT_TEN_SECONDS),
        );
        assert_eq!(shown.incoming, 1);
        assert_eq!(shown.outgoing(), Some((0, 0.0)));
    }

    /// A render between two steps shows what the step left: it starts no
    /// crossfade of its own.
    #[test]
    fn a_render_selecting_another_scene_starts_no_crossfade() {
        let shown = switcher().scenes_shown(
            Some(&showing_scene_0()),
            PullKind::Render,
            1,
            Some(AT_TEN_SECONDS),
        );
        assert_eq!(shown.outgoing(), None);
    }

    #[test]
    fn a_crossfade_ends_once_its_duration_has_passed() {
        let mut state = showing_scene_0();
        state.crossfade = Some(Crossfade {
            from_scene: 1,
            started_at_in_seconds: 7.0,
        });
        let shown = switcher().scenes_shown(Some(&state), PullKind::Step, 0, Some(AT_TEN_SECONDS));
        assert_eq!(shown.outgoing(), None);
    }

    /// `InputPins` reaches into a field holding pins of its own: the
    /// transition's clock and duration key the switcher while it has one.
    #[test]
    fn a_transitions_pins_are_inputs_while_there_is_one() {
        let mut switcher = switcher();
        assert_eq!(switcher.inputs().len(), 4);
        switcher.transition = None;
        assert_eq!(switcher.inputs().len(), 2);
    }
}
