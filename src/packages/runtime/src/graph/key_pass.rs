//! The key of every op output and every source, computed by the executor
//! before a pull: an op is a pure function of its inputs, so its key is its
//! configuration hash chained with its inputs' keys, and nothing per op is
//! needed. The exceptions are listed here, in one exhaustive match, so a
//! new op kind has to say where it belongs. See `218-Keys and Pull Execution.md`.

use crate::audio::AudioCapture;
use crate::prelude::*;
use std::hash::Hash;
use std::path::Path;
use variables::prelude::VariableStore;

/// What a pull's key pass reads: the function's inputs (with the keys
/// computed so far - every operand's, since operands come first), each op's
/// configuration key, and this pull's ambient values.
pub(crate) struct KeyContext<'a> {
    pub inputs: OpInputs<'a>,
    pub config_keys: &'a [Key],
    pub pull: PullId,
    pub variables: &'a dyn VariableStore,
    pub render_size: Option<ImageSize>,
    pub audio_capture: Option<&'a AudioCapture>,
    pub files_root: Option<&'a Path>,
}

/// The key of `op`'s outputs this pull.
pub(crate) fn op_key(op: OpIndex, desc: &OperationDesc, ctx: &KeyContext<'_>) -> Result<Key> {
    let config = ctx.config_keys[op.0];
    match desc {
        // Until step 4 of the runtime redesign makes state a source: the
        // switcher owns clocks and crossfade state, and a frame-history read
        // depends on a ring the executor cannot see before its producer ran.
        // Both run every pull. See `Graph Warm-Up.md` and `Feedback.md`.
        OperationDesc::Switcher(_) | OperationDesc::FrameHistoryRead(_) => {
            Ok(Key::of(&(config, ctx.pull)))
        }
        // Audio is a stepped value in step 4; until then the capture's own
        // version says whether new samples arrived.
        OperationDesc::AudioInput(_) => Ok(Key::of(&(
            config,
            ctx.audio_capture.map(AudioCapture::version),
        ))),
        // A relative path reads another file under another root.
        // TODO(LoadFile) the file's content hash belongs in the key too, once
        // the op reads a project asset (`208-Project Assets.md`).
        OperationDesc::LoadFile(_) => Ok(Key::of(&(pure_key(config, desc, ctx)?, ctx.files_root))),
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
        | OperationDesc::GenerateGlyphAtlas(_)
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
        | OperationDesc::VideoPlayer(_) => pure_key(config, desc, ctx),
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
