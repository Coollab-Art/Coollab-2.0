// See `54-Switcher Node.md` and `180-Switcher Selector and Transitions.md`

use crate::prelude::*;
use values::prelude::*;

/// See `54-Switcher Node.md`. Each scene is a function it calls; only the
/// active one runs, except while a transition is under way.
#[derive(Debug, Clone, Hash)]
pub struct OpSwitcher {
    pub label: Option<String>,
    pub active_scene: InputPin<DtyInt>,
    /// Whether Time/FrameIndex reset on scene change.
    pub reset_time_on_scene_change: InputPin<DtyBool>,
    pub scenes: Vec<FunctionId>,
    /// `None` cuts.
    pub transition: Option<Transition>,
}

/// A crossfade and what it takes to time one. They travel together because
/// neither pin means anything without a transition to run.
#[derive(Debug, Clone, Hash)]
pub struct Transition {
    /// `(outgoing image, incoming image, progress) -> image`.
    pub function: FunctionId,
    /// The clock progress is measured against.
    pub time: InputPin<DtyTime>,
    /// In seconds.
    pub duration: InputPin<DtyFloat>,
}

impl OpSwitcher {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.active_scene.from, self.reset_time_on_scene_change.from];
        if let Some(transition) = &self.transition {
            inputs.extend([transition.time.from, transition.duration.from]);
        }
        inputs
    }
}

impl Transition {
    /// The clock reading progress is measured against.
    fn now_in_seconds(&self, ctx: &GpuContext) -> Result<f64> {
        Ok(ctx.resolve(&self.time)?.time_in_seconds_f64())
    }

    fn duration_in_seconds(&self, ctx: &GpuContext) -> Result<f64> {
        Ok(ctx.resolve(&self.duration)?.0)
    }
}

/// A switch in progress: which scene is fading out, and since when.
#[derive(Debug, Clone, Copy)]
struct Crossfade {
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
    version: u64,
}

impl SwitcherState {
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// The state, to change: its version moves.
    pub(crate) fn bump_version(&mut self) -> &mut Self {
        self.version += 1;
        self
    }
}

impl OpSwitcher {
    /// Wraps an out-of-range index rather than erroring: the selector is a live
    /// control (a MIDI pad, an OSC message), and a button with nothing mapped
    /// to it must not black the output out. See `54-Switcher Node.md`.
    fn wrap(&self, index: i64) -> usize {
        index.rem_euclid(self.scenes.len().max(1) as i64) as usize
    }

    /// Begin showing `index`, crossfading from whatever is on screen.
    fn start_switch_to(&self, index: usize, ctx: &mut GpuContext) -> Result<()> {
        // Without a transition there is nothing to time, and no clock pin to
        // read either.
        let started_at_in_seconds = match &self.transition {
            Some(transition) => Some(transition.now_in_seconds(ctx)?),
            None => None,
        };
        // Read here rather than where a step advances the clocks, before its
        // pull, which cannot see a pin - and needn't, since the reset it
        // performs is already a frame behind.
        // TODO(Switcher) one frame late: the incoming scene shows one frame at
        // the outgoing scene's time. The real fix is the variables rework -
        // see [[Variable]] and [[Graph Warm-Up]].
        let BoolValue(reset_time) = ctx.resolve(&self.reset_time_on_scene_change)?;
        let scene = self.scenes.get(index).copied();
        let state = ctx.change_switcher_state()?;
        if let Some(crossfade) = crossfade_on_switch(state.active_index, started_at_in_seconds) {
            state.crossfade = Some(crossfade);
        }
        state.reset_pending = if reset_time { scene } else { None };
        state.active_index = Some(index);
        Ok(())
    }

    /// How far along a running crossfade is, and `None` once there is nothing
    /// left to blend. Answered before the outgoing scene renders, so a finished
    /// crossfade costs nothing.
    fn crossfade_progress(&self, ctx: &mut GpuContext) -> Result<Option<(Crossfade, f64)>> {
        // No transition to run, or no switch under way: the change was a cut.
        let (Some(transition), Some(crossfade)) = (
            &self.transition,
            ctx.switcher_state().and_then(|state| state.crossfade),
        ) else {
            return Ok(None);
        };
        let duration_in_seconds = transition.duration_in_seconds(ctx)?;
        let now_in_seconds = transition.now_in_seconds(ctx)?;
        Ok(progress(crossfade, now_in_seconds, duration_in_seconds)
            .map(|progress| (crossfade, progress)))
    }

    /// The image one scene produces this frame: its call is its index, so
    /// each scene keeps its own state.
    fn render_scene(&self, index: usize, ctx: &mut GpuContext) -> Result<CallOutcome> {
        let scene = *self
            .scenes
            .get(index)
            .with_internal_context(|| format!("Switcher has no scene {index}"))?;
        // Scenes are generators (no parent inputs).
        ctx.call(index, scene, &[])
    }

    /// The scenes a run of the switcher shows, from `state`, in a step or
    /// not: what the key pass plans its calls by before it runs. `selected`
    /// is the selector's value; `timing`, the clock's and the duration's,
    /// in seconds, which only a switcher with a transition reads.
    pub(crate) fn scenes_shown(
        &self,
        state: Option<&SwitcherState>,
        is_step: bool,
        selected: i64,
        timing: Option<(f64, f64)>,
    ) -> ScenesShown {
        let incoming = self.wrap(selected);
        let shown = state.and_then(|state| state.active_index);
        let mut crossfade = state.and_then(|state| state.crossfade);
        let now_in_seconds = timing.map(|(now, _)| now);
        if is_step
            && shown != Some(incoming)
            && let Some(started) = crossfade_on_switch(shown, now_in_seconds)
        {
            crossfade = Some(started);
        }
        let outgoing = match (crossfade, timing) {
            (Some(crossfade), Some((now_in_seconds, duration_in_seconds))) => {
                progress(crossfade, now_in_seconds, duration_in_seconds)
                    .map(|progress| (crossfade.from_scene, progress))
            }
            (Some(_), None) | (None, _) => None,
        };
        ScenesShown { incoming, outgoing }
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

    /// The key of the transition's progress argument.
    pub(crate) fn progress_key(progress: f64) -> Key {
        Self::progress_argument(progress).key
    }
}

/// What a switcher shows in a run: the scene selected, and while a
/// crossfade is under way, the scene fading out and how far along it is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ScenesShown {
    pub incoming: usize,
    pub outgoing: Option<(usize, f64)>,
}

/// The crossfade a switch starts, from the scene `shown` until then, at
/// `now_in_seconds` on the transition's clock: none without a transition
/// to time, nor from nothing. Switching away from a scene that was itself
/// still fading in keeps the one actually on screen as the outgoing image,
/// rather than one the user never saw settle.
fn crossfade_on_switch(shown: Option<usize>, now_in_seconds: Option<f64>) -> Option<Crossfade> {
    let (Some(from_scene), Some(started_at_in_seconds)) = (shown, now_in_seconds) else {
        return None;
    };
    Some(Crossfade {
        from_scene,
        started_at_in_seconds,
    })
}

/// How far along `crossfade` is, `None` once it is over.
fn progress(crossfade: Crossfade, now_in_seconds: f64, duration_in_seconds: f64) -> Option<f64> {
    // A zero duration is a cut the user asked for, not an error: it lands
    // past the end of the range checked below.
    let progress = if duration_in_seconds > 0.0 {
        (now_in_seconds - crossfade.started_at_in_seconds) / duration_in_seconds
    } else {
        1.0
    };
    (0.0..1.0).contains(&progress).then_some(progress)
}

impl Execute for OpSwitcher {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Switcher")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        if self.scenes.is_empty() {
            // A switcher with nothing to switch between still owes its consumer an
            // image, so it makes a transparent one - which needs a size, and a
            // graph producing a value has none.
            let render_size = ctx
                .shared
                .render_size
                .context("an empty switcher has no scene to take a size from, and this graph produces a value rather than an image, so it has no render size either")
                .fix("give the switcher a scene")?;
            return Ok(OpOutput::Ready(vec![Data::Image(ImageData::flat_color(
                ctx.output_key(0),
                0.,
                0.,
                0.,
                0.,
                render_size,
            ))]));
        }
        let IntValue(selected) = ctx.resolve(&self.active_scene)?;
        let index = self.wrap(selected);

        // Only a step moves the selection: a render between two steps shows
        // what the step selected.
        let shown = ctx.switcher_state().and_then(|state| state.active_index);
        if ctx.is_step() && shown != Some(index) {
            self.start_switch_to(index, ctx)?;
        }

        let CallOutcome::Output(incoming) = self.render_scene(index, ctx)? else {
            return Ok(OpOutput::Pending);
        };

        let Some((crossfade, progress)) = self.crossfade_progress(ctx)? else {
            let is_fading = ctx
                .switcher_state()
                .is_some_and(|state| state.crossfade.is_some());
            if ctx.is_step() && is_fading {
                ctx.change_switcher_state()?.crossfade = None;
            }
            return Ok(OpOutput::Ready(vec![incoming.data]));
        };

        let CallOutcome::Output(outgoing) = self.render_scene(crossfade.from_scene, ctx)? else {
            return Ok(OpOutput::Pending);
        };
        // `crossfade_progress` answered `Some`, which it only does with a
        // transition in hand.
        let Some(transition) = &self.transition else {
            return Err(internal_error!(
                "the Switcher's transition vanished mid-frame"
            ));
        };
        let arguments = [outgoing, incoming, Self::progress_argument(progress)];
        // The transition's call comes after the scenes'.
        let CallOutcome::Output(blended) =
            ctx.call(self.scenes.len(), transition.function, &arguments)?
        else {
            return Ok(OpOutput::Pending);
        };
        Ok(OpOutput::Ready(vec![blended.data]))
    }
}
