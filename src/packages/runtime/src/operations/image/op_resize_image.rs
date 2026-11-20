// See `33-Resize Node in RuntimeGraph.md` and `83-Node Parameters as Variables.md`

use crate::prelude::*;

/// Resizes an image to `target_size`, placed and filtered as its pins say; an
/// image already at that size passes through.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpResizeImage {
    pub label: Option<String>,
    pub image: InputPin<DtyAnyImage>,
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
        // TODO(GPU) an export downloads its image: resizing a CPU image on
        // the CPU might beat an upload, a blit and a download there.
        // Benchmark it.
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
