use crate::jobs::{Job, JobLane, JobSuccession, JobWork, Placeholder};
use crate::prelude::*;
use slots::{CoordinateFrame, DirectionRemap, Form, LeafType};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDecodeImage {
    pub data: InputPin<DtyBytes>,
    pub pixels: FilePixels,
}

/// What an image file's pixels are, which the file does not say: its
/// decoder gives them the type its reader knows them to be (a glTF material
/// knows its normal map, an image file's scene its format). Their width
/// follows the file's bit depth; whatever it is, they are decoded as the
/// type declared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FilePixels {
    /// A `Color`: sRGB, or linear past 1 in a float file.
    #[default]
    Color,
    /// Relative to the reference white, linear: an HDR or EXR file.
    Radiance,
    /// Directions in `frame`, mapped into [0, 1] (`v * 0.5 + 0.5`): a normal
    /// map. Kept mapped in 8 bits; unmapped from a deeper file, whose floats
    /// hold them as they are (`Encoding::admits`).
    MappedDirections(CoordinateFrame),
    /// A number in [0, 1], the first channel: an occlusion map.
    Normalized,
    /// Four numbers, one per channel, that the file packs together and
    /// nothing names apart: a glTF metallic-roughness map, a BRDF lookup
    /// table.
    // TODO(Slots) a Bundle of named members once its packing is designed
    // (`255-Bundles Erased at Codegen.md`): the metallic-roughness map is
    // `{roughness, metalness}`, each an `Image<Percentage>`.
    Vector4,
}

impl FilePixels {
    /// The encoding and format of these pixels in a file of `depth`.
    pub fn stored(self, depth: FileDepth) -> Result<Stored> {
        Stored::new(self.encoding(depth), self.format(depth))
    }

    /// What these pixels mean in a file of `depth`.
    fn encoding(self, depth: FileDepth) -> Encoding {
        match self {
            // A float file holds linear values, which may go past 1.
            FilePixels::Color if depth == FileDepth::Float => {
                Encoding::linear_color(AlphaEncoding::Straight)
            }
            // In range even as floats: a 16-bit file holds [0, 1].
            FilePixels::Color => Encoding::SRGB_STRAIGHT_IN_RANGE,
            // Linear, relative to the reference white: an 8 or 16-bit file
            // decoded into it from sRGB (`as_declared`).
            FilePixels::Radiance => Encoding::relative_radiance(AlphaEncoding::Straight),
            FilePixels::MappedDirections(frame) => Encoding::Direction3D {
                frame,
                remap: match depth {
                    FileDepth::Bits8 => DirectionRemap::HalfOffset,
                    FileDepth::Bits16 | FileDepth::Float => DirectionRemap::None,
                },
            },
            FilePixels::Normalized => Encoding::Percentage,
            FilePixels::Vector4 => Encoding::Vector4,
        }
    }

    /// How these pixels are stored once decoded from a file of `depth`.
    fn format(self, depth: FileDepth) -> Format {
        let normalized_format = match depth {
            FileDepth::Bits8 => Format::UNORM8,
            // TODO(Image) UNORM16 where the device has `TEXTURE_FORMAT_16BIT_NORM`:
            // F16 keeps 11 bits near 1, and works everywhere, the browser included.
            FileDepth::Bits16 => Format::F16,
            FileDepth::Float => Format::F32,
        };
        let float_format = match depth {
            FileDepth::Bits8 | FileDepth::Bits16 => Format::F16,
            FileDepth::Float => Format::F32,
        };
        match self {
            FilePixels::Color | FilePixels::MappedDirections(_) | FilePixels::Normalized => {
                normalized_format
            }
            FilePixels::Radiance | FilePixels::Vector4 => float_format,
        }
    }

    /// The type of an image of these pixels: what a file's decoder
    /// outputs, of whatever depth.
    pub fn image_type(self) -> LeafType {
        LeafType::holding(&self.encoding(FileDepth::Bits8), Form::IMAGE)
    }

    /// What stands in for these pixels while the file is decoded. `None`
    /// only were their encoding not to admit their format, which
    /// `every_file_pixels_are_admitted` rules out.
    fn placeholder(self) -> Option<Placeholder> {
        match self {
            FilePixels::Color => Some(Placeholder::TransparentImage),
            FilePixels::Radiance
            | FilePixels::MappedDirections(_)
            | FilePixels::Normalized
            | FilePixels::Vector4 => self
                .stored(FileDepth::Bits8)
                .ok()
                .map(Placeholder::BlankImage),
        }
    }

    /// `image`, of `depth`, as these pixels hold it: an 8 or 16-bit file read
    /// as `Radiance` decoded from sRGB into linear floats, and directions
    /// deeper than 8 bits unmapped, which is what `stored` says it holds. Any
    /// other as it is: its upload narrows it.
    fn as_declared(self, image: image::DynamicImage, depth: FileDepth) -> image::DynamicImage {
        match (self, depth) {
            (FilePixels::Radiance, FileDepth::Bits8 | FileDepth::Bits16) => {
                let mut linear = image.into_rgba32f();
                for pixel in linear.pixels_mut() {
                    for channel in &mut pixel.0[..3] {
                        *channel = Transfer::Srgb.channel_to_linear(*channel);
                    }
                }
                image::DynamicImage::ImageRgba32F(linear)
            }
            (FilePixels::MappedDirections(_), FileDepth::Bits16 | FileDepth::Float) => {
                let mut unmapped = image.into_rgba32f();
                for pixel in unmapped.pixels_mut() {
                    for channel in &mut pixel.0[..3] {
                        *channel = *channel * 2. - 1.;
                    }
                }
                image::DynamicImage::ImageRgba32F(unmapped)
            }
            (
                FilePixels::Radiance
                | FilePixels::Color
                | FilePixels::MappedDirections(_)
                | FilePixels::Normalized
                | FilePixels::Vector4,
                _,
            ) => image,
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

impl ExecuteJob for OpDecodeImage {
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let bytes = ctx.resolve(&self.data)?.0;
        let key = ctx.output_key(0);
        let pixels = self.pixels;
        Ok(Job {
            name: ctx.op_label()?.to_owned(),
            lane: JobLane::Cpu,
            work: JobWork::Compute(Box::new(move || {
                Ok(vec![Data::Image(decode(&bytes, pixels, key)?)])
            })),
        })
    }

    fn succession(&self) -> JobSuccession {
        JobSuccession::StartAtOnce
    }
}

impl OpTraits for OpDecodeImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |op| op.pixels.placeholder(),
        keying: Keying::Kind(|_| KeyKind::Pure),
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
        CpuImage(Arc::new(pixels.as_declared(image, depth))),
        pixels.stored(depth)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, Rgba, Rgba32FImage, RgbaImage};
    use slots::ValueType;

    fn encoded(image: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    /// A float file read as a `Color` keeps what it holds past 1, a `Color`
    /// still, never `Radiance`.
    #[test]
    fn a_float_file_read_as_a_color_keeps_its_overshoot() {
        let float =
            DynamicImage::ImageRgba32F(Rgba32FImage::from_pixel(1, 1, Rgba([2., 0.5, 0., 1.])));
        let image = decode(
            &encoded(float, ImageFormat::OpenExr),
            FilePixels::Color,
            Key::of(&()),
        )
        .unwrap();
        assert_eq!(image.stored().value_type(), ValueType::Color);
        assert!(!image.stored().encoding().is_in_range());
    }

    #[test]
    fn every_file_pixels_are_admitted() {
        let every_pixels = [
            FilePixels::Color,
            FilePixels::Radiance,
            FilePixels::MappedDirections(CoordinateFrame::Tangent),
            FilePixels::Normalized,
            FilePixels::Vector4,
        ];
        for pixels in every_pixels {
            for depth in [FileDepth::Bits8, FileDepth::Bits16, FileDepth::Float] {
                assert!(pixels.stored(depth).is_ok(), "{pixels:?} in {depth:?}");
                assert!(pixels.placeholder().is_some());
            }
        }
    }

    /// An 8-bit file read as `Radiance` is: linear, its sRGB decoded.
    #[test]
    fn an_8_bit_file_read_as_radiance_is_decoded_into_linear() {
        let srgb = DynamicImage::ImageRgba8(RgbaImage::from_pixel(1, 1, Rgba([188, 0, 255, 255])));
        let depth = FileDepth::Bits8;
        assert_eq!(
            FilePixels::Radiance.stored(depth).unwrap().value_type(),
            ValueType::Radiance
        );
        let linear = FilePixels::Radiance.as_declared(srgb, depth).into_rgba32f();
        let [red, green, blue, alpha] = linear.get_pixel(0, 0).0;
        assert!((red - 0.5).abs() < 0.01, "{red}");
        assert_eq!((green, blue, alpha), (0., 1., 1.));
    }
}
