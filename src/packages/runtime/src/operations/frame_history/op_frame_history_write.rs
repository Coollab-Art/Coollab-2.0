use crate::prelude::*;
use crate::system_variables::current_frame_index;

/// Captures its input image into the frame-history ring `history_id`. Owns
/// `max_frames_ago` - how far back a paired `FrameHistoryRead` may look.
///
/// The ring lives in the simulation, under the call the op runs in, reached
/// through the context.
#[derive(Debug, Clone, Hash)]
pub struct OpFrameHistoryWrite {
    pub history_id: FrameHistoryId,
    pub max_frames_ago: usize,
    pub image: InputPin<DtyImage>,
}

impl OpFrameHistoryWrite {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        // The frame index is read ambiently (not a version-contributing input), so
        // only the image counts: an unchanged image means an unchanged capture, so
        // the op cache-skips and leaves no redundant ring entry.
        vec![self.image.from]
    }
}

impl Execute for OpFrameHistoryWrite {
    fn label(&self) -> &str {
        "FrameHistoryWrite" // TODO(Feedback) maybe nice to show the history_id in the label?
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let frame_index = current_frame_index(ctx.shared.variables)?;
        // The `ImageData`, not the `PooledTexture` `resolve_image` yields:
        // retaining it is what keeps the pooled texture alive across frames.
        // Taken, since the ring keeps it.
        let image = ctx.take(&self.image)?;
        ctx.write_frame_history(
            self.history_id,
            self.max_frames_ago,
            frame_index,
            image.clone(),
        )?;
        // Pass the image through. The ring holding it is what keeps any op
        // from writing into it: a write goes in place only into an image its
        // writer holds alone (`225-Ownership and In-Place Writes.md`).
        Ok(vec![Data::Image(image)])
    }
}
