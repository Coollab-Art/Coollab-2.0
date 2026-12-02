use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpFlatColorImage {
    pub color: InputPin<DtyColor>,
    pub size: InputPin<DtyImageSize>,
    /// The encoding its compiler declared it produces, a constant colour's
    /// (`ImageData::flat_color_encoding`); `None` for a colour known only at
    /// runtime.
    pub declared_encoding: Option<Encoding>,
}

impl Execute for OpFlatColorImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let color = ctx.resolve(&self.color)?;
        let size = ctx.resolve(&self.size)?.0;
        let image = ImageData::flat_color(ctx.output_key(0), color, size);
        if let Some(declared) = &self.declared_encoding
            && image.encoding() != declared
        {
            return Err(internal_error!(
                "a flat colour declared {declared:?} holds {color:?}, which takes {:?}",
                image.encoding()
            ));
        }
        Ok(ExecuteOutcome::Ready(vec![Data::Image(image)]))
    }
}

impl OpTraits for OpFlatColorImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyColorImage::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
