use crate::jobs::{Job, JobLane, Placeholder};
use crate::prelude::*;
use slots::{CoordinateSpace, DirectionStorage};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDecodeImage {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
    pub pixels: FilePixels,
}

/// What an image file's pixels are, which the file does not say: its
/// decoder gives them the type its reader knows them to be (a glTF material
/// knows its normal map). Their width follows the file's bit depth.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FilePixels {
    /// A colour: sRGB, or linear light in an HDR file.
    #[default]
    Color,
    /// Directions in `space`, mapped into [0, 1] (`v * 0.5 + 0.5`): a normal
    /// map.
    MappedDirections(CoordinateSpace),
    /// A number in [0, 1], the first channel: an occlusion map.
    Normalized,
    /// Four numbers, one per channel, that the file packs together and
    /// nothing names apart: a glTF metallic-roughness map, a BRDF lookup
    /// table.
    // TODO(Slots) a Bundle of named members once its packing is designed
    // (`255-Bundles Erased at Codegen.md`): the metallic-roughness map is
    // `{roughness, metalness}`, each an `Image<Normalized>`.
    Vector4,
}

impl FilePixels {
    /// The encoding of these pixels in a file of `depth`.
    pub fn encoding(self, depth: FileDepth) -> Encoding {
        let normalized_width = match depth {
            FileDepth::Bits8 => NormalizedWidth::U8,
            // TODO(Image) U16 where the device has `TEXTURE_FORMAT_16BIT_NORM`:
            // F16 keeps 11 bits near 1, and works everywhere, the browser included.
            FileDepth::Bits16 => NormalizedWidth::F16,
            FileDepth::Float => NormalizedWidth::F32,
        };
        let float_width = match depth {
            FileDepth::Bits8 | FileDepth::Bits16 => FloatWidth::F16,
            FileDepth::Float => FloatWidth::F32,
        };
        match self {
            // An HDR file holds linear light, relative to the reference
            // white.
            FilePixels::Color if depth == FileDepth::Float => Encoding::Radiance {
                width: FloatWidth::F32,
                unit: RadianceUnit::Relative,
                alpha: AlphaEncoding::Straight,
            },
            // In range even as floats: a 16-bit file holds [0, 1].
            FilePixels::Color => Encoding::Color {
                storage: ColorStorage::new(normalized_width, ColorRange::InRange),
                space: ColorSpace::Srgb,
                alpha: AlphaEncoding::Straight,
            },
            FilePixels::MappedDirections(space) => Encoding::Direction3D {
                storage: DirectionStorage::Mapped(normalized_width),
                space,
            },
            FilePixels::Normalized => Encoding::Normalized(normalized_width),
            FilePixels::Vector4 => Encoding::Vector4(float_width),
        }
    }

    /// What stands in for these pixels while the file is decoded.
    fn placeholder(self) -> Placeholder {
        match self {
            FilePixels::Color => Placeholder::TransparentImage,
            FilePixels::MappedDirections(_) | FilePixels::Normalized | FilePixels::Vector4 => {
                Placeholder::BlankImage(self.encoding(FileDepth::Bits8))
            }
        }
    }
}

/// How many bits an image file stores per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDepth {
    Bits8,
    Bits16,
    Float,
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
        let pixels = self.pixels;
        Ok(Job {
            name: ctx.op_label()?.to_owned(),
            lane: JobLane::Cpu,
            run: Box::new(move || Ok(vec![Data::Image(decode(&bytes, pixels, key)?)])),
        })
    }
}

impl OpTraits for OpDecodeImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |op| Some(op.pixels.placeholder()),
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// `bytes` decoded, as an image of `key` whose pixels are `pixels`.
fn decode(bytes: &[u8], pixels: FilePixels, key: Key) -> Result<ImageData> {
    let image = image::load_from_memory(bytes)
        .context("Failed to decode image")
        .fix("the data may be corrupt, or in a format we do not support")?;
    let depth = match image {
        image::DynamicImage::ImageRgb32F(_) | image::DynamicImage::ImageRgba32F(_) => {
            FileDepth::Float
        }
        image::DynamicImage::ImageLuma16(_)
        | image::DynamicImage::ImageLumaA16(_)
        | image::DynamicImage::ImageRgb16(_)
        | image::DynamicImage::ImageRgba16(_) => FileDepth::Bits16,
        _ => FileDepth::Bits8,
    };
    Ok(ImageData::from_cpu(
        key,
        CpuImage(Arc::new(image)),
        pixels.encoding(depth),
    ))
}
