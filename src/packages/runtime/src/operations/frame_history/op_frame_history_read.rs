use crate::graph::RtFunction;
use crate::prelude::*;
use crate::system_variables::current_frame_index;
use std::hash::{DefaultHasher, Hash, Hasher};
use values::prelude::Value;

/// Serves a frame from the history ring `history_id`, `frames_ago` back. On a miss
/// (warmup, or `frames_ago` beyond the ring's capacity) it runs `fallback`, a
/// generator sub-sequence generated like a `Switcher` scene.
#[derive(Debug, Clone)]
pub struct OpFrameHistoryReadDesc {
    pub history_id: FrameHistoryId,
    pub frames_ago: InputPin<DtyInt>,
    pub fallback: RtFunctionDesc,
}

impl OpFrameHistoryReadDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.frames_ago.from]
    }
}

#[derive(Debug)]
pub struct OpFrameHistoryRead {
    history_id: FrameHistoryId,
    frames_ago: InputPin<DtyInt>,
    fallback: RtFunction,
}

impl OpFrameHistoryRead {
    pub fn new(wgpu: &WgpuContext, desc: &OpFrameHistoryReadDesc) -> Result<Self> {
        Ok(Self {
            history_id: desc.history_id,
            frames_ago: desc.frames_ago,
            fallback: RtFunction::new(wgpu, &desc.fallback)?,
        })
    }
}

impl Operation for OpFrameHistoryRead {
    fn label(&self) -> &str {
        "FrameHistoryRead"
    }

    fn preload(&mut self, ctx: &mut PreloadContext) {
        self.fallback.preload(ctx);
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let frame_index = current_frame_index(ctx.variables)?;
        let frames_ago = frames_ago_value(ctx.resolve_value(self.frames_ago.from)?)?;

        // `frames_ago < 1` is a runtime user error (the pin can be driven by any
        // variable), not a compiler bug - treat it as a miss and serve the fallback
        // rather than failing the whole render.
        // TODO(Feedback) surface a warning when frames_ago < 1.
        if frames_ago >= 1
            && let Some(entry) = ctx
                .frame_histories
                .get(self.history_id)
                .and_then(|history| history.sample(frame_index - frames_ago))
        {
            return Ok(vec![Data::Image(entry.image.clone())]);
        }

        // Miss (warmup, out of range, or frames_ago < 1): run the fallback generator.
        self.fallback.execute(&[], &mut ctx.shared_context())?;
        let data = self
            .fallback
            .output_data()
            .ok_or("FrameHistoryRead fallback produced no output")?;
        Ok(vec![data])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        let frame_index = current_frame_index(ctx.variables)?;
        let frames_ago = frames_ago_value(
            ctx.inputs
                .resolve_value(self.frames_ago.from, ctx.variables)?,
        )?;
        // A hit derives from the resolved entry's content version (not the live
        // producer). NOTE: this does NOT actually stabilize a frozen producer -
        // `content_version` is the render pass's input-hash, which churns with the
        // walking window, so feedback re-renders every frame (as old ping-pong did
        // too). True stabilization needs a content-derived version. A miss (warmup,
        // out of range, or `frames_ago < 1`) re-runs the fallback. See
        // `102-Frame History Feedback.md`.
        let entry = (frames_ago >= 1)
            .then(|| {
                ctx.frame_histories
                    .get(self.history_id)
                    .and_then(|history| history.sample(frame_index - frames_ago))
            })
            .flatten();
        match entry {
            Some(entry) => {
                let mut hasher = DefaultHasher::new();
                frames_ago.hash(&mut hasher);
                entry.content_version.hash(&mut hasher);
                Ok(OpVersion::DependsOn(hasher.finish()))
            }
            None => Ok(OpVersion::AlwaysChanges),
        }
    }
}

/// The resolved `frames_ago` value. Errors only on a non-int (a compiler bug -
/// the pin is typed `Int`). A `< 1` value is a runtime user error left for the
/// callers to handle gracefully (treated as a miss -> fallback), not rejected here.
fn frames_ago_value(value: Value) -> Result<i64> {
    match value {
        Value::Int(int) => Ok(int.0 as i64),
        other => {
            Err(format!("frames_ago pin fed by non-int value {other:?} (compiler bug)").into())
        }
    }
}
