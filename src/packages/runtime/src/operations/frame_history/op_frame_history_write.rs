use crate::prelude::*;
use crate::system_variables::current_frame_index;

/// Captures its input image into the frame-history ring `history_id`. Owns
/// `max_frames_ago` - how far back a paired `FrameHistoryRead` may look.
#[derive(Debug, Clone, Hash)]
pub struct OpFrameHistoryWriteDesc {
    pub history_id: FrameHistoryId,
    pub max_frames_ago: usize,
    pub image: InputPin<DtyImage>,
}

impl OpFrameHistoryWriteDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        // The frame index is read ambiently (not a version-contributing input), so
        // only the image counts: an unchanged image means an unchanged capture, so
        // the op cache-skips and leaves no redundant ring entry.
        vec![self.image.from]
    }
}

/// The ring lives in the simulation, under the call the op runs in, reached
/// through the context.
pub type OpFrameHistoryWrite = OpFrameHistoryWriteDesc;

impl Operation for OpFrameHistoryWrite {
    fn label(&self) -> &str {
        "FrameHistoryWrite" // TODO(Feedback) maybe nice to show the history_id in the label?
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let frame_index = current_frame_index(ctx.shared.variables)?;
        // The `ImageData`, not the `PooledTexture` `resolve_image` yields:
        // retaining it is what keeps the pooled texture alive across frames.
        let image = ctx.resolve(&self.image)?;
        ctx.write_frame_history(
            self.history_id,
            self.max_frames_ago,
            frame_index,
            image.clone(),
        );
        // Pass the image through (the ring retains it; that's safe because no op
        // ever mutates its input - the render pass deep-copies any attachment
        // input before writing, see `126-In-Place Attachment Mutation and Copy Insertion.md`).
        Ok(vec![Data::Image(image)])
    }
}
