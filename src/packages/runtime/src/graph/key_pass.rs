//! The key of every op output and every source, computed before a pull: an
//! op is a pure function of its inputs, so its key is its configuration
//! chained with its inputs' keys. A few kinds fold in more.

use crate::audio::AudioCapture;
use crate::graph::loaded_module::{PullKind, SimulationState};
use crate::graph::op_inputs::{render_size_key, variable_key};
use crate::operations::{OpCall, OpStateRead, OpSwitcher, TransitionTiming};
use crate::prelude::*;
use std::hash::Hash;
use std::path::Path;
use variables::prelude::VariableId;

/// What a pull's key pass reads. Its inputs hold the keys computed so far:
/// every operand's, since operands come first.
pub(crate) struct KeyContext<'a> {
    pub inputs: OpInputs<'a>,
    pub function: &'a Function,
    pub config_keys: &'a [Key],
    /// What feeds each op's input pins, in order (`Operation::inputs`).
    pub input_pins: &'a [Vec<OutputPinRef>],
    pub state: &'a SimulationState,
    /// A step may change what an op calls (a switcher starting a
    /// crossfade).
    pub pull: PullKind,
    pub path: CallPath,
    pub audio_capture: Option<&'a AudioCapture>,
    pub files_root: Option<&'a Path>,
}

/// How an op's key is made. Every op but a handful is `Pure`; the others
/// read something the key pass has to fold in itself. See
/// `218-Keys and Pull Execution.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyKind {
    /// Its configuration chained with its inputs' keys.
    Pure,
    /// Its inputs, and the version its state is at - which scene it shows,
    /// the crossfade under way.
    // HACK(Switcher) Until its PinSemantic redesign makes its clocks
    // arguments of its calls (`222-Flat Module.md`).
    Switcher,
    /// The state's entry it samples, when the key pass can tell which: when
    /// `steps_ago` comes from a source. Otherwise the step it reads in,
    /// which a render between two steps still finds
    /// (`223-Step and Render.md`).
    StateRead,
    /// The audio capture's version: whether new samples arrived.
    // TODO(Audio) Audio becomes a value a step advances, read by a render.
    AudioCapture,
    /// A file read with no content hash: `Pure`, plus the simulation's
    /// instance and the files root. A relative path reads another file under another
    /// root, and an instance re-reads its files - a recompile is how an edit
    /// on disk reaches the graph. A hashed file is `Pure`: the hash is in its
    /// configuration.
    UnhashedFile,
}

impl KeyKind {
    /// What the key reads beyond the op's inputs that changes from outside
    /// the function; `None` when nothing does.
    pub(crate) fn external_leaf(self) -> Option<ExternalLeaf> {
        match self {
            KeyKind::Pure => None,
            KeyKind::Switcher | KeyKind::StateRead => Some(ExternalLeaf::State),
            KeyKind::AudioCapture => Some(ExternalLeaf::AudioCapture),
            KeyKind::UnhashedFile => Some(ExternalLeaf::UnhashedFiles),
        }
    }
}

/// What a key depends on that changes from outside the op: one of the
/// function's arguments, or what changes from outside the function.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Leaf {
    Argument(usize),
    External(ExternalLeaf),
}

/// What a key depends on that changes from outside the function: a source
/// read by a pin, or what an exceptional `KeyKind` folds in. Ordered, so a
/// function's set of them hashes the same on every load.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum ExternalLeaf {
    Variable(VariableId),
    RenderSize,
    /// The simulation's state, which a step moves: a function reading it is
    /// keyed by the step, in its caller.
    // TODO(Runtime) Coarser than the op's own key - a switcher's version, a
    // read's sampled entry: a scene holding a delay of a still image re-runs
    // in its switcher every step.
    State,
    AudioCapture,
    /// What a file read with no content hash keys itself on: the
    /// simulation's instance and the files root.
    UnhashedFiles,
}

impl ExternalLeaf {
    /// Whether only a frame provides it: a module's warm-up, which has no
    /// variables, render size, state or audio, cannot.
    pub(crate) fn is_provided_by_a_frame(&self) -> bool {
        match self {
            ExternalLeaf::Variable(_)
            | ExternalLeaf::RenderSize
            | ExternalLeaf::State
            | ExternalLeaf::AudioCapture => true,
            ExternalLeaf::UnhashedFiles => false,
        }
    }

    /// The key of what this leaf reads, this pull, for `op`.
    fn current_key(&self, op: OpIndex, ctx: &KeyContext<'_>) -> Result<Key> {
        Ok(match self {
            ExternalLeaf::Variable(id) => variable_key(ctx.inputs.variables, id)?,
            ExternalLeaf::RenderSize => render_size_key(ctx.inputs.render_size)?,
            ExternalLeaf::State => Key::of(&(state_owner(op, ctx), ctx.state.step_count)),
            ExternalLeaf::AudioCapture => Key::of(&ctx.audio_capture.map(AudioCapture::version)),
            ExternalLeaf::UnhashedFiles => Key::of(&(ctx.state.instance, ctx.files_root)),
        })
    }
}

/// The key of `op`'s outputs this pull.
pub(crate) fn op_key(op: OpIndex, operation: &Operation, ctx: &KeyContext<'_>) -> Result<Key> {
    let config = *ctx
        .config_keys
        .get(op.0)
        .with_internal_context(|| format!("{op:?} has no configuration key"))?;
    match operation.key_kind() {
        KeyKind::Pure => pure_key(config, op, ctx),
        KeyKind::Switcher => {
            let version = ctx
                .state
                .switchers
                .get(&(ctx.path.clone(), op))
                .map(|state| state.version);
            Ok(Key::of(&(
                pure_key(config, op, ctx)?,
                state_owner(op, ctx),
                version,
            )))
        }
        KeyKind::StateRead => {
            let Operation::StateRead(read) = operation else {
                return Err(internal_error!("only a state read is keyed as one"));
            };
            state_read_key(op, read, pure_key(config, op, ctx)?, ctx)
        }
        KeyKind::AudioCapture => Ok(Key::of(&(
            config,
            ExternalLeaf::AudioCapture.current_key(op, ctx)?,
        ))),
        KeyKind::UnhashedFile => Ok(Key::of(&(
            pure_key(config, op, ctx)?,
            ExternalLeaf::UnhashedFiles.current_key(op, ctx)?,
        ))),
    }
}

/// `key`, with what the functions the op calls read from outside their
/// arguments: their `leaves`, which the op's own inputs do not show - a
/// per-channel body reading a variable re-runs when the variable moves.
pub(crate) fn with_callee_leaves(
    op: OpIndex,
    key: Key,
    leaves: &[ExternalLeaf],
    ctx: &KeyContext<'_>,
) -> Result<Key> {
    if leaves.is_empty() {
        return Ok(key);
    }
    let mut hasher = KeyHasher::new();
    key.hash(&mut hasher);
    for leaf in leaves {
        leaf.current_key(op, ctx)?.hash(&mut hasher);
    }
    Ok(hasher.finish_key())
}

/// The key of a state read: its `pure` key and the key of the value it
/// samples. When `steps_ago` is not known before the pull runs (an op's
/// output, an argument), the step instead.
fn state_read_key(op: OpIndex, read: &OpStateRead, pure: Key, ctx: &KeyContext<'_>) -> Result<Key> {
    let Some(steps_ago) = ctx.resolve_before_running(&read.steps_ago) else {
        return Ok(Key::of(&(pure, ExternalLeaf::State.current_key(op, ctx)?)));
    };
    let sampled = sampled_state(read, steps_ago?.0, ctx)?;
    Ok(Key::of(&(pure, sampled.map(|entry| entry.value.key))))
}

/// The entry of `read`'s state it samples `steps_ago` steps back; `None`
/// when it misses.
fn sampled_state<'a>(
    read: &OpStateRead,
    steps_ago: i64,
    ctx: &KeyContext<'a>,
) -> Result<Option<&'a StateEntry>> {
    Ok(sample_state(
        ctx.state.states.history(&ctx.path, read.id),
        ctx.state.step_count,
        steps_ago,
        ctx.function.state(read.id)?.history_depth,
    )
    .ok())
}

/// A call an op makes, as the key pass predicts it before the op runs: which
/// slot, whose function `Operation::call_slots` says.
#[derive(Debug, Clone)]
pub(crate) struct PredictedCall {
    pub slot: usize,
    pub arguments: Vec<PredictedArgument>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum PredictedArgument {
    Key(Key),
    /// The output of one of the op's earlier calls, by its position among
    /// them: a transition's scenes.
    OutputOf(usize),
}

/// What the key pass knows of the calls an op makes.
#[derive(Debug, Clone)]
pub(crate) enum PredictedCalls {
    Known(Vec<PredictedCall>),
    /// They depend on what the pull computes before the op runs - a
    /// selection read from another op, a buffer's channel count.
    Unknown,
}

/// The calls `operation`, at `op`, makes this pull, in the order it makes
/// them, predicted before it runs. Exhaustive, so that a new op kind says
/// which it calls (`228-Async Ops as Jobs.md`).
pub(crate) fn predicted_calls(
    op: OpIndex,
    operation: &Operation,
    ctx: &KeyContext<'_>,
) -> Result<PredictedCalls> {
    Ok(match operation {
        Operation::Call(call) => PredictedCalls::Known(vec![PredictedCall {
            slot: OpCall::FUNCTION_SLOT,
            arguments: call
                .arguments
                .iter()
                .map(|argument| {
                    ctx.inputs
                        .input_key(argument.from)
                        .map(PredictedArgument::Key)
                })
                .collect::<Result<_>>()?,
        }]),
        Operation::StateRead(read) => {
            let Some(steps_ago) = ctx.resolve_before_running(&read.steps_ago) else {
                return Ok(PredictedCalls::Unknown);
            };
            let is_hit = sampled_state(read, steps_ago?.0, ctx)?.is_some();
            PredictedCalls::Known(if is_hit {
                Vec::new()
            } else {
                // A miss calls the state's initial-value function.
                vec![PredictedCall {
                    slot: OpStateRead::INITIAL_SLOT,
                    arguments: Vec::new(),
                }]
            })
        }
        Operation::Switcher(switcher) => switcher_calls(op, switcher, ctx)?,
        Operation::PerChannel(_) => PredictedCalls::Unknown,
        // Which case runs is read off the option, which the pull computes:
        // in `Live`, a match with a case that may run jobs is volatile, so it
        // and its readers are keyed anew every pull.
        // TODO(Runtime) The lazy pull ("C", `Runtime.md` in the vault)
        // decides the match when it reaches it, with the option at hand.
        Operation::MatchOption(_) => PredictedCalls::Unknown,
        Operation::RenderPass(_)
        | Operation::ComputePass(_)
        | Operation::StateWrite(_)
        | Operation::ShaderModule(_)
        | Operation::BindGroupLayout(_)
        | Operation::Sampler(_)
        | Operation::RenderPipeline(_)
        | Operation::ComputePipeline(_)
        | Operation::FlatColorImage(_)
        | Operation::UninitializedDepth(_)
        | Operation::UninitializedImage(_)
        | Operation::ZeroedBuffer(_)
        | Operation::LoadFile(_)
        | Operation::EmbeddedFile(_)
        | Operation::DecodeImage(_)
        | Operation::VertexBuffer(_)
        | Operation::IndexBuffer(_)
        | Operation::UniformBuffer(_)
        | Operation::ColorAttachment(_)
        | Operation::DepthStencilAttachment(_)
        | Operation::MathExpression(_)
        | Operation::FloatToText(_)
        | Operation::TextTemplate(_)
        | Operation::ParseFont(_)
        | Operation::DefaultFont(_)
        | Operation::ParseString(_)
        | Operation::PlainTextToRichText(_)
        | Operation::MarkdownToRichText(_)
        | Operation::AnimateTextFall(_)
        | Operation::AnimateTextRotate(_)
        | Operation::AnimateTextScale(_)
        | Operation::ShapeText(_)
        | Operation::GenerateGlyphAtlas(_)
        | Operation::TextMesher(_)
        | Operation::ResizeImage(_)
        | Operation::ImageSize(_)
        | Operation::SplitImageSize(_)
        | Operation::ImageSizeFromComponents(_)
        | Operation::MultiChannelBufferToImage(_)
        | Operation::Convert(_)
        | Operation::ConvertTimeToFloat(_)
        | Operation::ConvertFloatToInt(_)
        | Operation::OrbitCamera(_)
        | Operation::AudioInput(_)
        | Operation::Fft(_)
        | Operation::AudioVolume(_)
        | Operation::VideoPlayer(_) => PredictedCalls::Known(Vec::new()),
    })
}

/// The scenes a switcher shows this pull, and its transition while one
/// runs, when its selector and its clock are known before it runs.
// HACK(Switcher) Planned from its state through `OpSwitcher::scenes_shown`,
// which its run calls too, until its PinSemantic redesign makes the
// selection and the crossfade arguments of its calls.
fn switcher_calls(
    op: OpIndex,
    switcher: &OpSwitcher,
    ctx: &KeyContext<'_>,
) -> Result<PredictedCalls> {
    let Some(selected) = ctx.resolve_before_running(&switcher.active_scene) else {
        return Ok(PredictedCalls::Unknown);
    };
    let timing = match &switcher.transition {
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
    let shown = switcher.scenes_shown(state, ctx.pull, selected?.0, timing);
    let scene = |index: usize| PredictedCall {
        slot: OpSwitcher::scene_slot(index),
        arguments: Vec::new(),
    };
    let mut calls = vec![scene(shown.incoming)];
    if let (Some((outgoing, progress)), Some(_)) = (shown.outgoing, &switcher.transition) {
        calls.push(scene(outgoing));
        calls.push(PredictedCall {
            slot: switcher.transition_slot(),
            // The transition's (from: the outgoing scene, to: the incoming
            // one, progress).
            arguments: vec![
                PredictedArgument::OutputOf(1),
                PredictedArgument::OutputOf(0),
                PredictedArgument::Key(OpSwitcher::progress_key(progress)),
            ],
        });
    }
    Ok(PredictedCalls::Known(calls))
}

impl KeyContext<'_> {
    /// `pin`'s value when the key pass can read it before anything runs: a
    /// constant, a variable, the render size. `None` for an op's output, or
    /// an argument, which a call planned ahead of time has not been passed.
    fn resolve_before_running<T: PinType>(&self, pin: &InputPin<T>) -> Option<Result<T::Output>> {
        let OutputPinRef::Source(index) = pin.from else {
            return None;
        };
        match self.inputs.sources.get(index.0)? {
            Source::Constant(_) | Source::Variable(_) | Source::RenderSize => {
                Some(self.inputs.resolve(pin))
            }
            Source::GraphInput { .. } | Source::Date => None,
        }
    }
}

/// Whose state an op reads: the simulation's, at the op's call and
/// position.
fn state_owner<'a>(op: OpIndex, ctx: &'a KeyContext<'_>) -> (Key, &'a CallPath, usize) {
    (ctx.state.instance, &ctx.path, op.0)
}

/// An op that is a function of its inputs alone: its configuration chained
/// with its inputs' keys.
fn pure_key(config: Key, op: OpIndex, ctx: &KeyContext<'_>) -> Result<Key> {
    let mut hasher = KeyHasher::new();
    config.hash(&mut hasher);
    let input_pins = ctx
        .input_pins
        .get(op.0)
        .with_internal_context(|| format!("{op:?} has no input pins listed"))?;
    for &from in input_pins {
        ctx.inputs.input_key(from)?.hash(&mut hasher);
    }
    Ok(hasher.finish_key())
}
