use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpDecodeImageDesc {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl OpDecodeImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.data.from]
    }
}

pub type OpDecodeImage = OpDecodeImageDesc;

/// The extensions of the image files `OpDecodeImage` can decode, lowercase
/// and without the dot.
pub fn image_file_extensions() -> Vec<&'static str> {
    image::ImageFormat::all()
        .filter(|format| format.reading_enabled())
        .flat_map(|format| format.extensions_str().iter().copied())
        .collect()
}

/// Whether `OpDecodeImage` can decode the file at `path`, by its extension.
pub fn is_image_file(path: &std::path::Path) -> bool {
    utils::extension_lowercase(path)
        .is_some_and(|extension| image_file_extensions().contains(&extension.as_str()))
}

impl Operation for OpDecodeImageDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("DecodeImage")
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let bytes = ctx.resolve(&self.data)?.0;
        // TODO(Runtime) Decodes on the UI thread, inside the render: a Cpu-lane job the runtime hands to a spawner, keeping the previous output meanwhile.
        let image = image::load_from_memory(&bytes)
            .context("Failed to decode image")
            .fix("the data may be corrupt, or in a format we do not support")?;
        let is_hdr = matches!(
            image,
            image::DynamicImage::ImageRgb32F(_) | image::DynamicImage::ImageRgba32F(_)
        );
        let color_space = if is_hdr {
            ColorSpace::LinearRgb
        } else {
            ColorSpace::Srgb
        };
        let image_data = ImageData::from_cpu(CpuImage(Arc::new(image)), color_space);
        Ok(vec![Data::Image(image_data)])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
