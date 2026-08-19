use crate::prelude::*;

#[derive(Debug, Clone)]
pub struct OpDecodeImageDesc {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl OpDecodeImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.data.from]
    }
}

/// The runtime op has no state beyond its desc, so it *is* the desc. Stateful
/// ops instead embed the desc as a field. See `91-IrNode Unification.md`.
pub type OpDecodeImage = OpDecodeImageDesc;

impl Operation for OpDecodeImageDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("DecodeImage")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let bytes = ctx.resolve_bytes(self.data.from)?;
        let image = image::load_from_memory(&bytes).map_err(|e| {
            format!("Failed to decode image: {e} - the data may be corrupt, or in a format we do not support")
        })?;
        // No flipv(): wgpu textures have Y=0 at top, matching image file convention.
        // The Y-flip for OpenGL-convention shaders is handled in the sampling
        // functions (IMG_NORM_PIXEL, IMG_PIXEL).
        let image_data = ImageData::from_cpu(CpuImage(Arc::new(image)), ColorSpace::Srgb);
        Ok(vec![Data::Image(image_data)])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
