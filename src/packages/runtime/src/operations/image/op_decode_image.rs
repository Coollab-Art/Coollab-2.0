use crate::jobs::{Job, JobLane};
use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpDecodeImage {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl OpDecodeImage {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.data.from]
    }
}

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

impl Execute for OpDecodeImage {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("DecodeImage")
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let bytes = ctx.resolve(&self.data)?.0;
        let key = ctx.output_key(0);
        Ok(OpOutput::Job(Job {
            name: self.label().to_owned(),
            lane: JobLane::Cpu,
            run: Box::new(move || Ok(vec![Data::Image(decode(&bytes, key)?)])),
        }))
    }
}

/// `bytes` decoded, as an image of `key`.
fn decode(bytes: &[u8], key: Key) -> Result<ImageData> {
    let image = image::load_from_memory(bytes)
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
    Ok(ImageData::from_cpu(
        key,
        CpuImage(Arc::new(image)),
        color_space,
    ))
}
