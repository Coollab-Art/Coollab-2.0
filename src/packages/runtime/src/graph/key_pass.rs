//! The key of every op output and every source, computed by the executor
//! before a pull: an op is a pure function of its inputs, so its key is its
//! configuration hash chained with its inputs' keys, and nothing per op is
//! needed. The exceptions are listed here, in one exhaustive match
//! (`key_kind`), so a new op kind has to say where it belongs. See `218-Keys and Pull Execution.md`.

use crate::audio::AudioCapture;
use crate::graph::op_inputs::{render_size_key, variable_key};
use crate::prelude::*;
use std::hash::Hash;
use std::path::Path;
use variables::prelude::{VariableId, VariableStore};

/// What a pull's key pass reads: the function's inputs (with the keys
/// computed so far - every operand's, since operands come first), each op's
/// configuration key, and this pull's ambient values.
pub(crate) struct KeyContext<'a> {
    pub inputs: OpInputs<'a>,
    pub config_keys: &'a [Key],
    /// The instance the function is: see `KeyKind::UnhashedFile`.
    pub instance: u64,
    pub pull: PullId,
    pub variables: &'a dyn VariableStore,
    pub render_size: Option<ImageSize>,
    pub audio_capture: Option<&'a AudioCapture>,
    pub files_root: Option<&'a Path>,
}

/// How an op's key is made. Every op but a handful is `Pure`; the others
/// read something the key pass has to fold in itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyKind {
    /// Its configuration chained with its inputs' keys.
    Pure,
    /// Unique to the pull. Until step 4 of the runtime redesign makes state
    /// a source: the switcher owns clocks and crossfade state, and a
    /// frame-history read depends on a ring the executor cannot see before
    /// its producer ran. Both run every pull. See `Graph Warm-Up.md` and
    /// `Feedback.md`.
    PerPull,
    /// The audio capture's version: whether new samples arrived. Audio is a
    /// stepped value in step 4.
    AudioCapture,
    /// A file read with no content hash: `Pure`, plus the function instance
    /// and the files root. A relative path reads another file under another
    /// root, and an instance re-reads its files - a recompile is how an edit
    /// on disk reaches the graph. A hashed file is `Pure`: the hash is in its
    /// configuration.
    UnhashedFile,
}

impl KeyKind {
    /// What the key reads beyond the op's inputs that changes from outside
    /// the function; `None` when nothing does.
    pub(crate) fn leaf(self) -> Option<Leaf> {
        match self {
            KeyKind::Pure => None,
            KeyKind::PerPull => Some(Leaf::Pull),
            KeyKind::AudioCapture => Some(Leaf::AudioCapture),
            KeyKind::UnhashedFile => Some(Leaf::FilesRoot),
        }
    }
}

/// What a key depends on that changes from outside the function: a source
/// read by a pin, or what an exceptional `KeyKind` folds in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Leaf {
    Variable(VariableId),
    RenderSize,
    Argument(usize),
    Pull,
    AudioCapture,
    FilesRoot,
}

pub(crate) fn key_kind(operation: &Operation) -> KeyKind {
    match operation {
        Operation::Switcher(_) | Operation::FrameHistoryRead(_) => KeyKind::PerPull,
        Operation::AudioInput(_) => KeyKind::AudioCapture,
        Operation::LoadFile(load) if load.content_hash.is_none() => KeyKind::UnhashedFile,
        Operation::LoadFile(_)
        | Operation::GenerateGlyphAtlas(_)
        | Operation::RenderPass(_)
        | Operation::ComputePass(_)
        | Operation::FrameHistoryWrite(_)
        | Operation::ShaderModule(_)
        | Operation::BindGroupLayout(_)
        | Operation::BindGroup(_)
        | Operation::Sampler(_)
        | Operation::RenderPipeline(_)
        | Operation::ComputePipeline(_)
        | Operation::FlatColorImage(_)
        | Operation::UninitializedDepth(_)
        | Operation::UninitializedImage(_)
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
        | Operation::ParseString(_)
        | Operation::PlainTextToRichText(_)
        | Operation::MarkdownToRichText(_)
        | Operation::AnimateTextFall(_)
        | Operation::AnimateTextRotate(_)
        | Operation::AnimateTextScale(_)
        | Operation::ShapeText(_)
        | Operation::TextMesher(_)
        | Operation::ResizeImage(_)
        | Operation::ImageSize(_)
        | Operation::ImageSizeComponent(_)
        | Operation::ImageSizeFromComponents(_)
        | Operation::MultiChannelBufferToImage(_)
        | Operation::Convert(_)
        | Operation::ConvertTimeToFloat(_)
        | Operation::ConvertFloatToInt(_)
        | Operation::OrbitCamera(_)
        | Operation::Fft(_)
        | Operation::AudioVolume(_)
        | Operation::PerChannel(_)
        | Operation::VideoPlayer(_) => KeyKind::Pure,
    }
}

/// The key of `op`'s outputs this pull.
pub(crate) fn op_key(op: OpIndex, operation: &Operation, ctx: &KeyContext<'_>) -> Result<Key> {
    let config = ctx.config_keys[op.0];
    match key_kind(operation) {
        KeyKind::Pure => pure_key(config, operation, ctx),
        KeyKind::PerPull => Ok(Key::of(&(config, ctx.pull))),
        KeyKind::AudioCapture => Ok(Key::of(&(
            config,
            ctx.audio_capture.map(AudioCapture::version),
        ))),
        KeyKind::UnhashedFile => Ok(Key::of(&(
            pure_key(config, operation, ctx)?,
            ctx.instance,
            ctx.files_root,
        ))),
    }
}

/// `key`, with what the functions the op calls read from outside their
/// arguments: their `leaves`, which the op's own inputs do not show - a
/// per-channel body reading a variable re-runs when the variable moves.
pub(crate) fn with_callee_leaves(key: Key, leaves: &[Leaf], ctx: &KeyContext<'_>) -> Result<Key> {
    if leaves.is_empty() {
        return Ok(key);
    }
    let mut hasher = KeyHasher::new();
    key.hash(&mut hasher);
    for leaf in leaves {
        let leaf_key = match leaf {
            Leaf::Variable(id) => variable_key(ctx.variables, id)?,
            Leaf::RenderSize => render_size_key(ctx.render_size)?,
            Leaf::Pull => Key::of(&ctx.pull),
            Leaf::AudioCapture => Key::of(&ctx.audio_capture.map(AudioCapture::version)),
            Leaf::FilesRoot => Key::of(&(ctx.instance, ctx.files_root)),
            Leaf::Argument(slot) => {
                return Err(internal_error!(
                    "a callee's argument {slot} counted as what it reads from outside"
                ));
            }
        };
        leaf_key.hash(&mut hasher);
    }
    Ok(hasher.finish_key())
}

/// An op that is a function of its inputs alone: its configuration chained
/// with its inputs' keys.
fn pure_key(config: Key, operation: &Operation, ctx: &KeyContext<'_>) -> Result<Key> {
    let mut hasher = KeyHasher::new();
    config.hash(&mut hasher);
    for from in operation.inputs() {
        ctx.inputs
            .input_key(from, ctx.variables, ctx.render_size)?
            .hash(&mut hasher);
    }
    Ok(hasher.finish_key())
}
