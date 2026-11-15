// See `54-Switcher Node.md` and `180-Switcher Selector and Transitions.md`

use crate::graph::PullKind;
use crate::prelude::*;
use values::prelude::*;

/// See `54-Switcher Node.md`. Each scene is a function it calls; only the
/// active one runs, except while a transition is under way.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSwitcher {
    pub label: Option<String>,
    pub active_scene: InputPin<DtyInt>,
    /// Whether Time/FrameIndex reset on scene change.
    pub reset_time_on_scene_change: InputPin<DtyBool>,
    /// Never empty: a switcher with no scene expands to a flat color.
    pub scenes: Vec<FunctionId>,
    /// `None` cuts.
    #[input_pins]
    pub transition: Option<Transition>,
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
    pub duration: InputPin<DtyFloat>,
}

/// The transition's clock reading and duration, which only a switcher with a
/// transition reads.
#[derive(Debug, Clone, Copy)]
struct TransitionTiming {
    now_in_seconds: f64,
    duration_in_seconds: f64,
}

impl Transition {
    fn timing(&self, ctx: &GpuContext) -> Result<TransitionTiming> {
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
    /// The scene `execute` last selected.
    active_index: Option<usize>,
    /// The scene whose Time/FrameIndex the next step resets: set by
    /// `execute` when it sees a new scene and the reset is asked for, hence
    /// the one-frame lag.
    pub(crate) reset_pending: Option<FunctionId>,
    crossfade: Option<Crossfade>,
    /// Moves at each change: what the switcher's key reads instead of the
    /// state itself.
    pub(crate) version: u64,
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
            version,
        } = self;
        Self {
            active_index,
            reset_pending: None,
            crossfade,
            version,
        }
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
    /// The transition's call slot, after the scenes', each at its index:
    /// each scene keeps its own state.
    fn transition_slot(&self) -> usize {
        self.scenes.len()
    }

    /// The function each call slot runs: the scenes, then the transition
    /// (`transition_slot`).
    fn slot_functions(&self) -> Vec<FunctionId> {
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
    /// selector's value: what `execute` calls, and what the key pass plans
    /// its calls by before it runs. Only a step starts a crossfade: a render
    /// between two steps shows the one the step left.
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
    fn remember_shown(&self, shown: ScenesShown, ctx: &mut GpuContext) -> Result<()> {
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
        let progress = Value::Float(FloatValue(progress));
        KeyedData {
            key: Key::of(&progress),
            data: Data::Value(progress),
        }
    }

    /// The scenes it shows this pull, and its transition while one runs,
    /// when its selector and its clock are known before it runs.
    // HACK(Switcher) Planned from its state through `scenes_shown`, which
    // its run calls too, until its PinSemantic redesign makes the selection
    // and the crossfade arguments of its calls.
    fn predicted_calls(&self, op: OpIndex, ctx: &KeyContext<'_>) -> Result<PredictedCalls> {
        let Some(selected) = ctx.resolve_before_running(&self.active_scene) else {
            return Ok(PredictedCalls::Unknown);
        };
        let timing = match &self.transition {
            Some(transition) => {
                let (Some(now), Some(duration)) = (
                    ctx.resolve_before_running(&transition.time),
                    ctx.resolve_before_running(&transition.duration),
                ) else {
                    return Ok(PredictedCalls::Unknown);
                };
                Some(TransitionTiming {
                    now_in_seconds: now?.time_in_seconds_f64(),
                    duration_in_seconds: duration?.0,
                })
            }
            None => None,
        };
        let state = ctx.state.switchers.get(&(ctx.path.clone(), op));
        let shown = self.scenes_shown(state, ctx.pull, selected?.0, timing);
        let scene = |index: usize| PredictedCall {
            slot: index,
            arguments: Vec::new(),
        };
        let mut calls = vec![scene(shown.incoming)];
        if let (Some((outgoing, progress)), Some(_)) = (shown.outgoing(), &self.transition) {
            calls.push(scene(outgoing));
            calls.push(PredictedCall {
                slot: self.transition_slot(),
                // The transition's (from: the outgoing scene, to: the
                // incoming one, progress), as `execute` passes them.
                arguments: vec![
                    PredictedArgument::OutputOf(1),
                    PredictedArgument::OutputOf(0),
                    PredictedArgument::Key(Self::progress_argument(progress).key),
                ],
            });
        }
        Ok(PredictedCalls::Known(calls))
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
        if self.scenes.is_empty() {
            return Err(internal_error!(
                "a switcher with no scene reached the runtime, which its expansion makes a flat color"
            ));
        }
        let IntValue(selected) = ctx.resolve(&self.active_scene)?;
        let timing = match &self.transition {
            Some(transition) => Some(transition.timing(ctx)?),
            None => None,
        };
        let shown = self.scenes_shown(ctx.switcher_state(), ctx.pull_kind(), selected, timing);
        if ctx.is_step() {
            self.remember_shown(shown, ctx)?;
        }

        // Scenes are generators (no parent inputs).
        let CallOutcome::Output(incoming) = ctx.call(shown.incoming, &[])? else {
            return Ok(ExecuteOutcome::Pending);
        };
        let Some((outgoing, progress)) = shown.outgoing() else {
            return Ok(ExecuteOutcome::Ready(vec![incoming.data]));
        };
        let CallOutcome::Output(outgoing) = ctx.call(outgoing, &[])? else {
            return Ok(ExecuteOutcome::Pending);
        };
        let arguments = [outgoing, incoming, Self::progress_argument(progress)];
        Ok(ctx.call(self.transition_slot(), &arguments)?.into())
    }
}

impl OpTraits for OpSwitcher {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Switcher,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |op, _| Ok(CallSlots::Fixed(op.slot_functions())),
        predicted_calls: |switcher, op, ctx| switcher.predicted_calls(op, ctx),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin<T>() -> InputPin<T> {
        InputPin::new(OutputPinRef::Source(SourceIndex(0)))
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
