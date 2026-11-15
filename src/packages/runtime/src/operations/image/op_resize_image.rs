// See `33-Resize Node in RuntimeGraph.md`, `81-Render Size at the Output Boundary.md`,
// and `83-Node Parameters as Variables.md`

use crate::prelude::*;

/// For deliberate, in-graph resizing to a chosen resolution. NOT how the graph
/// output is fit to the requested render size - the runtime does that at the
/// output boundary. See `81-Render Size at the Output Boundary.md`.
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

        // TODO(GPU) benchmark to see if uploadGpu+resizeGpu+download is faster than CPU resize.
        // Ensure GPU texture exists so resized() takes the fast GPU blit path.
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
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
