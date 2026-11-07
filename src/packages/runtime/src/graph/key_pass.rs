//! The key of every op output and every source, computed by the executor
//! before a pull: an op is a pure function of its inputs, so its key is its
//! configuration hash chained with its inputs' keys, and nothing per op is
//! needed. The exceptions are listed here, in one exhaustive match
//! (`key_kind`), so a new op kind has to say where it belongs. See `218-Keys and Pull Execution.md`.

use crate::audio::AudioCapture;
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
    /// The instance the function is: see `KeyKind::PureInInstance`.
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
    /// `Pure` within one function instance: the op's output also depends
    /// on what it computed before (the glyph atlas's packing), so two
    /// instances may not share it, nor anything downstream.
    PureInInstance,
    /// `PureInInstance` and the files root: a relative path reads another
    /// file under another root, and an instance re-reads its files - a
    /// recompile is how an edit on disk reaches the graph.
    // TODO(LoadFile) the file's content hash belongs in the key instead of
    // the instance, once the op reads a project asset (`208-Project Assets.md`):
    // instances would then share what they read.
    PureInInstanceUnderFilesRoot,
}

impl KeyKind {
    /// What the key reads beyond the op's inputs that changes from outside
    /// the function; `None` when nothing does.
    pub(crate) fn leaf(self) -> Option<Leaf> {
        match self {
            KeyKind::Pure | KeyKind::PureInInstance => None,
            KeyKind::PerPull => Some(Leaf::Pull),
            KeyKind::AudioCapture => Some(Leaf::AudioCapture),
            KeyKind::PureInInstanceUnderFilesRoot => Some(Leaf::FilesRoot),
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

pub(crate) fn key_kind(desc: &OperationDesc) -> KeyKind {
    match desc {
        OperationDesc::Switcher(_) | OperationDesc::FrameHistoryRead(_) => KeyKind::PerPull,
        OperationDesc::AudioInput(_) => KeyKind::AudioCapture,
        OperationDesc::LoadFile(_) => KeyKind::PureInInstanceUnderFilesRoot,
        OperationDesc::GenerateGlyphAtlas(_) => KeyKind::PureInInstance,
        OperationDesc::RenderPass(_)
        | OperationDesc::ComputePass(_)
        | OperationDesc::FrameHistoryWrite(_)
        | OperationDesc::ShaderModule(_)
        | OperationDesc::BindGroupLayout(_)
        | OperationDesc::BindGroup(_)
        | OperationDesc::Sampler(_)
        | OperationDesc::RenderPipeline(_)
        | OperationDesc::ComputePipeline(_)
        | OperationDesc::FlatColorImage(_)
        | OperationDesc::UninitializedDepth(_)
        | OperationDesc::UninitializedImage(_)
        | OperationDesc::EmbeddedFile(_)
        | OperationDesc::DecodeImage(_)
        | OperationDesc::VertexBuffer(_)
        | OperationDesc::IndexBuffer(_)
        | OperationDesc::UniformBuffer(_)
        | OperationDesc::ColorAttachment(_)
        | OperationDesc::DepthStencilAttachment(_)
        | OperationDesc::MathExpression(_)
        | OperationDesc::FloatToText(_)
        | OperationDesc::TextTemplate(_)
        | OperationDesc::ParseFont(_)
        | OperationDesc::ParseString(_)
        | OperationDesc::PlainTextToRichText(_)
        | OperationDesc::MarkdownToRichText(_)
        | OperationDesc::AnimateTextFall(_)
        | OperationDesc::AnimateTextRotate(_)
        | OperationDesc::AnimateTextScale(_)
        | OperationDesc::ShapeText(_)
        | OperationDesc::TextMesher(_)
        | OperationDesc::ResizeImage(_)
        | OperationDesc::ImageSize(_)
        | OperationDesc::ImageSizeComponent(_)
        | OperationDesc::ImageSizeFromComponents(_)
        | OperationDesc::MultiChannelBufferToImage(_)
        | OperationDesc::Convert(_)
        | OperationDesc::ConvertTimeToFloat(_)
        | OperationDesc::ConvertFloatToInt(_)
        | OperationDesc::OrbitCamera(_)
        | OperationDesc::Fft(_)
        | OperationDesc::AudioVolume(_)
        | OperationDesc::PerChannel(_)
        | OperationDesc::VideoPlayer(_) => KeyKind::Pure,
    }
}

/// The key of `op`'s outputs this pull.
pub(crate) fn op_key(op: OpIndex, desc: &OperationDesc, ctx: &KeyContext<'_>) -> Result<Key> {
    let config = ctx.config_keys[op.0];
    match key_kind(desc) {
        KeyKind::Pure => pure_key(config, desc, ctx),
        KeyKind::PerPull => Ok(Key::of(&(config, ctx.pull))),
        KeyKind::AudioCapture => Ok(Key::of(&(
            config,
            ctx.audio_capture.map(AudioCapture::version),
        ))),
        KeyKind::PureInInstance => Ok(Key::of(&(pure_key(config, desc, ctx)?, ctx.instance))),
        KeyKind::PureInInstanceUnderFilesRoot => Ok(Key::of(&(
            pure_key(config, desc, ctx)?,
            ctx.instance,
            ctx.files_root,
        ))),
    }
}

/// An op that is a function of its inputs alone: its configuration chained
/// with its inputs' keys.
fn pure_key(config: Key, desc: &OperationDesc, ctx: &KeyContext<'_>) -> Result<Key> {
    let mut hasher = KeyHasher::new();
    config.hash(&mut hasher);
    for from in desc.inputs() {
        ctx.inputs
            .input_key(from, ctx.variables, ctx.render_size)?
            .hash(&mut hasher);
    }
    Ok(hasher.finish_key())
}
