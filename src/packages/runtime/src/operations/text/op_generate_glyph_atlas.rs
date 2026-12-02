use crate::image_data::{CpuImage, ImageData};
use crate::prelude::*;
use utils::lock;

/// Packs the glyphs of `layout` into one image, in the order the layout meets
/// them.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpGenerateGlyphAtlas {
    pub font_system: InputPin<DtyFontSystem>,
    pub layout: InputPin<DtyTextLayout>,
}

const ATLAS_SIZE: i32 = 1024;

impl Execute for OpGenerateGlyphAtlas {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let font_system = ctx.resolve(&self.font_system)?;
        let layout = ctx.resolve(&self.layout)?;

        let mut font_system = lock(&font_system);
        let mut allocator = etagere::AtlasAllocator::new(etagere::size2(ATLAS_SIZE, ATLAS_SIZE));
        let mut atlas = image::RgbaImage::new(ATLAS_SIZE as u32, ATLAS_SIZE as u32);
        let mut swash_cache = cosmic_text::SwashCache::new();
        let mut glyph_infos = GlyphInfoMap::new();

        for glyph in &layout.glyphs {
            if glyph_infos.contains_key(&glyph.cache_key) {
                continue;
            }
            let Some(image) = swash_cache.get_image_uncached(&mut font_system, glyph.cache_key)
            else {
                continue;
            };
            let width = image.placement.width as i32;
            let height = image.placement.height as i32;
            if width <= 0 || height <= 0 {
                continue;
            }

            // 1px padding around each glyph prevents linear-filter bleed.
            let allocation = allocator
                .allocate(etagere::size2(width + 2, height + 2))
                .context("the glyph atlas is full")
                .fix("use fewer distinct glyph sizes and styles, or a smaller font size")?;
            // The actual glyph pixels start 1px inside the allocation.
            let origin_x = allocation.rectangle.min.x + 1;
            let origin_y = allocation.rectangle.min.y + 1;

            let bytes_per_pixel: usize = match image.content {
                cosmic_text::SwashContent::Color => 4,
                cosmic_text::SwashContent::SubpixelMask => 3,
                cosmic_text::SwashContent::Mask => 1,
            };
            let pixel_count = width as usize * height as usize;
            if image.data.len() < pixel_count * bytes_per_pixel {
                return Err(internal_error!(
                    "a {width}x{height} glyph image holds {} bytes, fewer than its pixels",
                    image.data.len()
                ));
            }
            let pixels = image.data.chunks_exact(bytes_per_pixel).take(pixel_count);
            // Premultiplied, so the filter sampling a glyph's edge mixes in the
            // transparent padding's nothing rather than its black.
            let premultiplied = |[red, green, blue]: [u8; 3], alpha: u8| {
                let times_alpha =
                    |channel: u8| ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8;
                image::Rgba([
                    times_alpha(red),
                    times_alpha(green),
                    times_alpha(blue),
                    alpha,
                ])
            };
            for (pixel_index, pixel) in pixels.enumerate() {
                let color = match *pixel {
                    // RGBA.
                    [red, green, blue, alpha] => premultiplied([red, green, blue], alpha),
                    // RGB subpixel, averaged to a single alpha.
                    [red, green, blue] => {
                        let average = ((red as u16 + green as u16 + blue as u16) / 3) as u8;
                        premultiplied([255; 3], average)
                    }
                    // A single alpha byte.
                    [alpha] => premultiplied([255; 3], alpha),
                    _ => return Err(internal_error!("a glyph pixel of {} bytes", pixel.len())),
                };
                let x = (pixel_index % width as usize) as i32;
                let y = (pixel_index / width as usize) as i32;
                atlas.put_pixel((origin_x + x) as u32, (origin_y + y) as u32, color);
            }

            // UVs of the actual glyph area (inside the padding).
            glyph_infos.insert(
                glyph.cache_key,
                GlyphInfo {
                    uv: [
                        origin_x as f32 / ATLAS_SIZE as f32,
                        origin_y as f32 / ATLAS_SIZE as f32,
                        (origin_x + width) as f32 / ATLAS_SIZE as f32,
                        (origin_y + height) as f32 / ATLAS_SIZE as f32,
                    ],
                    left: image.placement.left,
                    top: image.placement.top,
                    width: image.placement.width,
                    height: image.placement.height,
                },
            );
        }

        // sRGB bytes, as a colour glyph's are (a coverage mask's white reads
        // the same in any space), premultiplied: kept 8-bit, a quarter of what
        // a linear image would take as `Rgba32Float`.
        let atlas_image = ImageData::from_cpu(
            ctx.output_key(0),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(atlas))),
            Encoding::SRGB_U8_PREMULTIPLIED,
        );

        // In `GlyphAtlasOutputs` field order - the compiler-side struct is the
        // mirror of this list, and `runtime` cannot see it to check.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Image(atlas_image),
            Data::GlyphInfoMap(Arc::new(glyph_infos)),
        ]))
    }
}

impl OpTraits for OpGenerateGlyphAtlas {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || {
            Some(vec![
                DtyColorImage::data_type(),
                DtyGlyphInfoMap::data_type(),
            ])
        },
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
