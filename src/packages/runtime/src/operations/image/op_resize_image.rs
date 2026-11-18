// See `33-Resize Node in RuntimeGraph.md` and `83-Node Parameters as Variables.md`

use crate::prelude::*;

/// Resizes an image to `target_size`: a resize in the graph, and the fit of
/// a root's image to the render size its driver gives
/// (`253-Root Fitted to the Render Size.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpResizeImage {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub target_size: InputPin<DtyImageSize>,
    pub placement: InputPin<DtyResizePlacement>,
    pub filter: InputPin<DtyInterpolationFilter>,
}

impl Execute for OpResizeImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        // Resolve parameters before borrowing ctx mutably for the texture work.
        let behaviour = ResizeBehaviour {
            placement: ctx.resolve_enum(&self.placement)?,
            filter: ctx.resolve_enum(&self.filter)?,
        };
        let target_size = ctx.resolve(&self.target_size)?.0;
        let input_image = ctx.resolve(&self.image)?;
        // Already at the size: nothing to upload, the root of its size shown
        // as it is.
        if input_image.size()? == target_size {
            return Ok(ExecuteOutcome::Ready(vec![Data::Image(input_image)]));
        }
        // On the GPU, so `resized` blits: what the preview shows stays there,
        // and the upload is cached, so a resized panel draws once more rather
        // than resizing the source on the CPU.
        // TODO(GPU) an export downloads its image: a CPU image resized on the
        // CPU might beat an upload, a blit and a download there. Benchmark it.
        input_image.to_gpu_texture(&mut ctx.frame_context())?;

        let resized = input_image.resized(target_size, behaviour, &mut ctx.frame_context())?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(resized)]))
    }
}

impl OpTraits for OpResizeImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
