//! The key of every op output and every source, computed by the executor
//! before a pull: an op is a pure function of its inputs, so its key is its
//! configuration hash chained with its inputs' keys, and nothing per op is
//! needed. The exceptions are listed here, in one exhaustive match, so a
//! new op kind has to say where it belongs. See `218-Keys and Pull Execution.md`.

use crate::audio::AudioCapture;
use crate::prelude::*;
use std::hash::Hash;
use values::prelude::{ImageSizeValue, Value, hash_value};
use variables::prelude::VariableStore;

/// What a pull's key pass reads: the function's static data, this pull's
/// ambient values, and the keys computed so far (every operand's, since
/// operands come first).
pub(crate) struct KeyContext<'a> {
    pub pull: PullId,
    pub variables: &'a dyn VariableStore,
    pub render_size: Option<ImageSize>,
    pub audio_capture: Option<&'a AudioCapture>,
    pub arguments: &'a [KeyedData],
    pub sources: &'a [Source],
    pub constant_keys: &'a [Option<Key>],
    pub config_hashes: &'a [Key],
    pub keys: &'a [Option<Key>],
}

/// The key of `op`'s outputs this pull.
pub(crate) fn op_key(op: OpIndex, desc: &OperationDesc, ctx: &KeyContext<'_>) -> Result<Key> {
    let config = ctx.config_hashes[op.0];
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
        | OperationDesc::LoadFile(_)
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
        | OperationDesc::VideoPlayer(_) => {
            let mut hasher = KeyHasher::new();
            config.hash(&mut hasher);
            for from in desc.inputs() {
                input_key(from, ctx)?.hash(&mut hasher);
            }
            Ok(hasher.finish_key())
        }
    }
}

/// The key of what feeds a pin: the producing op's key this pull, or the
/// source's.
pub(crate) fn input_key(from: OutputPinRef, ctx: &KeyContext<'_>) -> Result<Key> {
    match from {
        OutputPinRef::Operation { op, .. } => ctx.keys[op.0].with_internal_context(|| {
            format!("operand {op:?} has no key yet (operand order invariant violated)")
        }),
        OutputPinRef::Source(index) => source_key(
            &ctx.sources[index.0],
            ctx.constant_keys[index.0],
            ctx.variables,
            ctx.render_size,
            ctx.arguments,
        ),
    }
}

/// A source's key is its value: a constant and a variable holding the same
/// value key the same, which is what lets a cache serve both.
pub(crate) fn source_key(
    source: &Source,
    constant_key: Option<Key>,
    variables: &dyn VariableStore,
    render_size: Option<ImageSize>,
    arguments: &[KeyedData],
) -> Result<Key> {
    match source {
        Source::Constant(_) => constant_key.internal_context("a constant source has no key"),
        Source::Variable(id) => {
            let named = variables
                .get(id)
                .with_context(|| format!("value pin's variable '{id}' not found"))?;
            let mut hasher = KeyHasher::new();
            hash_value(named.value.value(), &mut hasher);
            Ok(hasher.finish_key())
        }
        // See `97-ImageSize Value and Conversions.md`.
        Source::RenderSize => {
            let render_size = render_size
                .context("this graph reads the render size, but it produces a value rather than an image, so it has no render size")
                .fix("output an image, or drop the render-size node")?;
            Ok(Key::of(&Value::ImageSize(ImageSizeValue(render_size))))
        }
        Source::GraphInput { slot } => Ok(arguments
            .get(*slot)
            .with_internal_context(|| format!("graph input slot {slot} not supplied"))?
            .key),
        Source::Date => Err(internal_error!(
            "pin fed by source {source:?} (compiler bug)"
        )),
    }
}

/// Whether the op is a root of a pull though nothing reads it: it writes
/// something a later pull reads.
pub(crate) fn is_sink(desc: &OperationDesc) -> bool {
    match desc {
        OperationDesc::FrameHistoryWrite(_) => true,
        OperationDesc::RenderPass(_)
        | OperationDesc::ComputePass(_)
        | OperationDesc::FrameHistoryRead(_)
        | OperationDesc::ShaderModule(_)
        | OperationDesc::BindGroupLayout(_)
        | OperationDesc::BindGroup(_)
        | OperationDesc::Sampler(_)
        | OperationDesc::RenderPipeline(_)
        | OperationDesc::ComputePipeline(_)
        | OperationDesc::FlatColorImage(_)
        | OperationDesc::UninitializedDepth(_)
        | OperationDesc::UninitializedImage(_)
        | OperationDesc::LoadFile(_)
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
        | OperationDesc::Switcher(_)
        | OperationDesc::OrbitCamera(_)
        | OperationDesc::AudioInput(_)
        | OperationDesc::Fft(_)
        | OperationDesc::AudioVolume(_)
        | OperationDesc::PerChannel(_)
        | OperationDesc::VideoPlayer(_) => false,
    }
}
