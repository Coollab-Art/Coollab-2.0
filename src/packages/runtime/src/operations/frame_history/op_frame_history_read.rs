use crate::prelude::*;
use crate::system_variables::current_frame_index;

/// Serves a frame from the history ring `history_id`, `frames_ago` back. On a miss
/// (warmup, or `frames_ago` beyond the ring's capacity) it calls `fallback`, a
/// generator function, like a `Switcher` scene.
#[derive(Debug, Clone, Hash)]
pub struct OpFrameHistoryReadDesc {
    pub history_id: FrameHistoryId,
    pub frames_ago: InputPin<DtyInt>,
    pub fallback: FunctionId,
}

impl OpFrameHistoryReadDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.frames_ago.from]
    }
}

/// The ring lives in the simulation, under the call the op runs in, reached
/// through the context.
pub type OpFrameHistoryRead = OpFrameHistoryReadDesc;

impl Operation for OpFrameHistoryRead {
    fn label(&self) -> &str {
        "FrameHistoryRead"
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let frame_index = current_frame_index(ctx.shared.variables)?;
        let frames_ago = ctx.resolve(&self.frames_ago)?.0;

        // `frames_ago < 1` is a runtime user error (the pin can be driven by any
        // variable), not a compiler bug - treat it as a miss and serve the fallback
        // rather than failing the whole render, and say so.
        if frames_ago < 1 {
            ctx.warn(
                user_error!(
                    "a frame history is read {frames_ago} frames ago: it shows its fallback"
                )
                .fix("read it 1 frame ago or more"),
            );
        } else if let Some(entry) = ctx
            .frame_history(self.history_id)
            .and_then(|history| history.sample(frame_index - frames_ago))
        {
            return Ok(vec![Data::Image(entry.image.clone())]);
        }

        // Miss (warmup, out of range, or frames_ago < 1): call the fallback generator.
        Ok(vec![ctx.call(0, self.fallback, &[])?.data])
    }
}
