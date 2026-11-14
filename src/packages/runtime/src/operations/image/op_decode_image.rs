use crate::jobs::{Job, JobLane, Placeholder};
use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDecodeImage {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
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

impl ExecuteJob for OpDecodeImage {
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let bytes = ctx.resolve(&self.data)?.0;
        let key = ctx.output_key(0);
        Ok(Job {
            name: ctx.op_label()?.to_owned(),
            kind: OperationKind::DecodeImage,
            lane: JobLane::Cpu,
            run: Box::new(move || Ok(vec![Data::Image(decode(&bytes, key)?)])),
        })
    }
}

impl OpTraits for OpDecodeImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| Some(Placeholder::TransparentImage),
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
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
