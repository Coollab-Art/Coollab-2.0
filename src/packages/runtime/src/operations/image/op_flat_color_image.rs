use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpFlatColorImage {
    pub color: InputPin<DtyColor>,
    pub size: InputPin<DtyImageSize>,
    /// How its compiler declared it stores what it produces, a constant
    /// colour's (`ImageData::flat_color_storage`); `None` for a colour known
    /// only at runtime.
    pub declared_stored: Option<Stored>,
}

impl Execute for OpFlatColorImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let color = ctx.resolve(&self.color)?;
        let size = ctx.resolve(&self.size)?.0;
        let image = ImageData::flat_color(ctx.output_key(0), color, size, ImageSpan::default());
        if let Some(declared) = &self.declared_stored
            && image.stored() != declared
        {
            return Err(internal_error!(
                "a flat colour declared {declared:?} holds {color:?}, which takes {:?}",
                image.stored()
            ));
        }
        Ok(ExecuteOutcome::Ready(vec![Data::Image(image)]))
    }
}

impl OpTraits for OpFlatColorImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
