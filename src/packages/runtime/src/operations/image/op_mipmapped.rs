use crate::prelude::*;

/// The image with its mip chain, for a pass that reads it above level 0: no
/// other texture has one. See `240-Mipmaps Where Read.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMipmapped {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub filtering: MipFiltering,
}

/// How each level of a mip chain is filtered from the one above.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MipFiltering {
    /// A colour: in linear premultiplied light, averaging what its pixels
    /// emit, then stored in the image's encoding.
    LinearLight,
    /// The numbers as they are stored: data, a normal map.
    AsStored,
}

impl Execute for OpMipmapped {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let key = ctx.output_key(0);
        let mipmapped = image.mipmapped(key, self.filtering, &mut ctx.frame_context())?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(mipmapped)]))
    }
}

impl OpTraits for OpMipmapped {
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
