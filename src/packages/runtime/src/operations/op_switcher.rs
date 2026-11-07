// See `54-Switcher Node.md` and `180-Switcher Selector and Transitions.md`

use crate::graph::RtFunction;
use crate::prelude::*;
use values::prelude::*;
use variables::prelude::*;

/// See `54-Switcher Node.md`. Each scene is an alternative sub-sequence; only
/// the active one runs, except while a transition is under way.
#[derive(Debug, Clone, Hash)]
pub struct OpSwitcherDesc {
    pub label: Option<String>,
    pub active_scene: InputPin<DtyInt>,
    /// Whether Time/FrameIndex reset on scene change.
    pub reset_time_on_scene_change: InputPin<DtyBool>,
    pub scenes: Vec<RtFunctionDesc>,
    /// `None` cuts.
    pub transition: Option<TransitionDesc>,
}

/// A crossfade and what it takes to time one. They travel together because
/// neither pin means anything without a transition to run.
#[derive(Debug, Clone, Hash)]
pub struct TransitionDesc {
    /// `(outgoing image, incoming image, progress) -> image`.
    pub function: RtFunctionDesc,
    /// The clock progress is measured against.
    pub time: InputPin<DtyTime>,
    /// In seconds.
    pub duration: InputPin<DtyFloat>,
}

impl OpSwitcherDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.active_scene.from, self.reset_time_on_scene_change.from];
        if let Some(transition) = &self.transition {
            inputs.extend([transition.time.from, transition.duration.from]);
        }
        inputs
    }
}

/// The crossfade and its two pins, materialized. Mirrors `TransitionDesc`:
/// holding them together is what makes "no transition, no clock to read" a
/// fact rather than a rule.
#[derive(Debug)]
struct Transition {
    function: RtFunction,
    time: InputPin<DtyTime>,
    duration: InputPin<DtyFloat>,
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

/// Runtime materialization of `OpSwitcherDesc`. Owns one `RtFunction` per
/// scene plus one for the transition, and forwards execution to whichever
/// scene is selected - or to both ends of the crossfade while one is running.
#[derive(Debug)]
pub struct OpSwitcher {
    label: String,
    active_scene: InputPin<DtyInt>,
    reset_time_on_scene_change: InputPin<DtyBool>,
    subgraphs: Vec<RtFunction>,
    transition: Option<Transition>,
    /// Each scene's own variables, so a scene change can reset its
    /// Time/FrameIndex. Derived from the scene descs - a compilation unit
    /// declares its variables, so nobody has to keep a parallel list in sync.
    variables_per_subgraph: Vec<Vec<VariableId>>,
    /// The scene `execute` last selected.
    active_index: Option<usize>,
    /// Set by `execute` when it sees a new scene and the reset is asked for,
    /// consumed by the *next* `on_before_frame` - hence the one-frame lag.
    reset_pending: Option<usize>,
    crossfade: Option<Crossfade>,
    /// Bumped every execute, and handed to the transition as its arguments'
    /// version.
    execution_count: u64,
}

impl OpSwitcher {
    pub fn new(gpu: &GpuDevice, desc: &OpSwitcherDesc) -> Result<Self> {
        let mut subgraphs = Vec::with_capacity(desc.scenes.len());
        for scene_desc in &desc.scenes {
            subgraphs.push(RtFunction::new(gpu, scene_desc)?);
        }
        Ok(Self {
            label: desc.label.clone().unwrap_or_else(|| "Switcher".to_owned()),
            active_scene: desc.active_scene,
            reset_time_on_scene_change: desc.reset_time_on_scene_change,
            subgraphs,
            transition: desc
                .transition
                .as_ref()
                .map(|transition| {
                    Ok::<_, utils::Error>(Transition {
                        function: RtFunction::new(gpu, &transition.function)?,
                        time: transition.time,
                        duration: transition.duration,
                    })
                })
                .transpose()?,
            variables_per_subgraph: desc
                .scenes
                .iter()
                .map(|scene| {
                    scene
                        .all_variables()
                        .into_iter()
                        .map(|(id, _)| id.clone())
                        .collect()
                })
                .collect(),
            active_index: None,
            reset_pending: None,
            crossfade: None,
            execution_count: 0,
        })
    }

    /// Wraps an out-of-range index rather than erroring: the selector is a live
    /// control (a MIDI pad, an OSC message), and a button with nothing mapped
    /// to it must not black the output out. See `54-Switcher Node.md`.
    fn wrap(&self, index: i64) -> usize {
        index.rem_euclid(self.subgraphs.len().max(1) as i64) as usize
    }

    fn reset_subgraph_variables(&self, subgraph_index: usize, variables: &mut dyn VariableStore) {
        let Some(var_ids) = self.variables_per_subgraph.get(subgraph_index) else {
            return;
        };
        for var_id in var_ids {
            let Some(named_variable) = variables.get_mut(var_id) else {
                continue;
            };
            match &mut named_variable.value {
                ValueWithMetadata::Time(value, _) => {
                    value.reset();
                }
                ValueWithMetadata::FrameIndex(value, _) => {
                    value.reset();
                }
                _ => {}
            }
        }
    }

    /// Begin showing `index`, crossfading from whatever is on screen.
    fn start_switch_to(&mut self, index: usize, ctx: &GpuContext) -> Result<()> {
        // Switching away from a scene that was itself still fading in keeps the
        // one actually on screen as the outgoing image, rather than one the
        // user never saw settle. Without a transition there is nothing to time,
        // and no clock pin to read either.
        let started_at_in_seconds = match &self.transition {
            Some(transition) => Some(transition.now_in_seconds(ctx)?),
            None => None,
        };
        if let (Some(previous), Some(started_at_in_seconds)) =
            (self.active_index, started_at_in_seconds)
        {
            self.crossfade = Some(Crossfade {
                from_scene: previous,
                started_at_in_seconds,
            });
        }
        // Read here rather than in `on_before_frame`, which cannot see a pin -
        // and needn't, since the reset it performs is already a frame behind.
        let BoolValue(reset_time) = ctx.resolve(&self.reset_time_on_scene_change)?;
        self.reset_pending = reset_time.then_some(index);
        self.active_index = Some(index);
        Ok(())
    }

    /// How far along a running crossfade is, and `None` once there is nothing
    /// left to blend. Answered before the outgoing scene renders, so a finished
    /// crossfade costs nothing.
    fn crossfade_progress(&self, ctx: &GpuContext) -> Result<Option<(Crossfade, f64)>> {
        // No transition to run, or no switch under way: the change was a cut.
        let (Some(transition), Some(crossfade)) = (&self.transition, self.crossfade) else {
            return Ok(None);
        };
        // A zero duration is a cut the user asked for, not an error: it lands
        // past the end of the range checked below.
        let duration_in_seconds = transition.duration_in_seconds(ctx)?;
        let progress = if duration_in_seconds > 0.0 {
            (transition.now_in_seconds(ctx)? - crossfade.started_at_in_seconds)
                / duration_in_seconds
        } else {
            1.0
        };
        Ok((0.0..1.0)
            .contains(&progress)
            .then_some((crossfade, progress)))
    }

    /// The image one scene produces this frame. Takes the scenes rather than
    /// `&mut self` so the caller can hold the transition at the same time.
    fn render_scene(
        subgraphs: &mut [RtFunction],
        index: usize,
        ctx: &mut GpuContext,
    ) -> Result<Data> {
        let subgraph = subgraphs
            .get_mut(index)
            .ok_or_else(|| internal_error!("Switcher has no scene {index}"))?;
        // Scenes are generators (no parent inputs).
        subgraph.execute(&[], &mut ctx.shared_context())?;
        subgraph
            .output_data()
            .ok_or_else(|| internal_error!("Switcher scene {index} has no output"))
    }
}

impl OpSwitcher {
    fn scenes_on_screen(&self) -> [Option<usize>; 2] {
        [
            self.active_index,
            self.crossfade.map(|crossfade| crossfade.from_scene),
        ]
    }
}

impl Operation for OpSwitcher {
    fn label(&self) -> &str {
        &self.label // TODO(Switcher) should store an Option<String>, and fallback to "Switcher" here. This avoids storing the "Switcher" string unnecessarily
    }

    fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        // TODO(Switcher) one frame late: which scene to reset is only known once
        // `execute` has resolved the `active_scene` pin, and this is the only
        // place variables are mutable. The incoming scene therefore shows one
        // frame at the outgoing scene's time. The real fix is the variables
        // rework - see [[Variable]] and [[Graph Warm-Up]].
        if let Some(index) = self.reset_pending.take() {
            self.reset_subgraph_variables(index, variables);
        }
    }

    /// The scenes on screen - both ends of a crossfade, since both are
    /// running - and the transition, ready for the next switch.
    fn live_functions(&self) -> Vec<&RtFunction> {
        let on_screen = self.scenes_on_screen();
        self.subgraphs
            .iter()
            .enumerate()
            .filter(|(index, _)| on_screen.contains(&Some(*index)))
            .map(|(_, subgraph)| subgraph)
            .chain(
                self.transition
                    .iter()
                    .map(|transition| &transition.function),
            )
            .collect()
    }

    fn live_functions_mut(&mut self) -> Vec<&mut RtFunction> {
        let on_screen = self.scenes_on_screen();
        self.subgraphs
            .iter_mut()
            .enumerate()
            .filter(|(index, _)| on_screen.contains(&Some(*index)))
            .map(|(_, subgraph)| subgraph)
            .chain(
                self.transition
                    .iter_mut()
                    .map(|transition| &mut transition.function),
            )
            .collect()
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        // Always re-render the active subgraph for now.
        // TODO(Switcher): optimize by hashing active_subgraph_index + active scene's output version. (NB: it's more complicated than that, we could replace the scene 3 with another scene. See Obsidian "Image Switcher" page) (cf same todo in op_subgraph)
        Ok(OpVersion::AlwaysChanges)
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        if self.subgraphs.is_empty() {
            // A switcher with nothing to switch between still owes its consumer an
            // image, so it makes a transparent one - which needs a size, and a
            // graph producing a value has none.
            let render_size = ctx
                .render_size
                .context("an empty switcher has no scene to take a size from, and this graph produces a value rather than an image, so it has no render size either")
                .fix("give the switcher a scene")?;
            return Ok(vec![Data::Image(ctx.flat_colors.get(
                0.,
                0.,
                0.,
                0.,
                render_size,
            ))]);
        }
        self.execution_count += 1;

        let IntValue(selected) = ctx.resolve(&self.active_scene)?;
        let index = self.wrap(selected);

        if self.active_index != Some(index) {
            self.start_switch_to(index, ctx)?;
        }

        let incoming = Self::render_scene(&mut self.subgraphs, index, ctx)?;

        let Some((crossfade, progress)) = self.crossfade_progress(ctx)? else {
            self.crossfade = None;
            return Ok(vec![incoming]);
        };

        let outgoing = Self::render_scene(&mut self.subgraphs, crossfade.from_scene, ctx)?;
        // Versioned by the execute counter: the progress changes every frame, so
        // a constant version would let the transition's own operations cache
        // their first frame and never move again.
        let versioned = |data| VersionedData {
            data,
            version: self.execution_count,
        };
        let arguments = [
            versioned(outgoing),
            versioned(incoming),
            versioned(Data::Value(Value::Float(FloatValue(progress)))),
        ];
        // `crossfade_progress` answered `Some`, which it only does with a
        // transition in hand.
        let Some(transition) = self.transition.as_mut() else {
            return Err(internal_error!(
                "the Switcher's transition vanished mid-frame"
            ));
        };
        transition.function.execute(
            &[&arguments[0], &arguments[1], &arguments[2]],
            &mut ctx.shared_context(),
        )?;
        Ok(vec![transition.function.output_data().ok_or_else(
            || internal_error!("the Switcher's transition has no output"),
        )?])
    }
}
