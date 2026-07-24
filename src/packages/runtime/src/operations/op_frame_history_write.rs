use crate::prelude::*;
use crate::system_variables::current_frame_index;

/// Captures its input image into the frame-history ring `history_id`. Owns
/// `max_frames_ago` - how far back a paired `FrameHistoryRead` may look.
#[derive(Debug, Clone)]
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

// Stateless: the ring lives in the `OpSequence`'s `FrameHistoryStore`, reached
// through the context - the op holds no runtime state beyond the desc.
pub type OpFrameHistoryWrite = OpFrameHistoryWriteDesc;

impl Operation for OpFrameHistoryWrite {
    fn label(&self) -> &str {
        "FrameHistoryWrite" // TODO(Feedback) maybe nice to show the history_id in the label?
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let frame_index = current_frame_index(ctx.variables)?;
        let (image, content_version) = ctx.resolve_image_with_version(self.image.from)?;
        ctx.frame_histories.write(
            self.history_id,
            self.max_frames_ago,
            frame_index,
            image.clone(),
            content_version,
        );
        // Pass the image through (the ring retains it; that's safe because no op
        // ever mutates its input - the render pass deep-copies any attachment
        // input before writing, see `126-In-Place Attachment Mutation and Copy Insertion.md`).
        Ok(vec![Data::Image(image)])
    }

    fn kind(&self) -> OpKind {
        // Retaining an `ImageData` (an Arc clone) issues no GPU command, but the
        // input is a GPU texture; marking it `Gpu` keeps it in the same encoder
        // batch as its producing render pass instead of forcing a flush.
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
