use crate::image_data::{ColorSpace, CpuImage, ImageData};
use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpGenerateGlyphAtlasDesc {
    pub label: Option<String>,
    pub font_system: InputPin<DtyFontSystem>,
    pub layout: InputPin<DtyTextLayout>,
}

impl OpGenerateGlyphAtlasDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.font_system.from, self.layout.from]
    }
}

const ATLAS_SIZE: i32 = 1024;

/// Packs the glyphs of a layout into one image, in the order the layout
/// meets them: its output is a function of its inputs, so it is cached by
/// its key like any op, and two simulations showing the same text share it.
/// A changed text packs anew.
pub type OpGenerateGlyphAtlas = OpGenerateGlyphAtlasDesc;

impl Operation for OpGenerateGlyphAtlasDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Generate Glyph Atlas")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let font_system = ctx.resolve(&self.font_system)?;
        let layout = ctx.resolve(&self.layout)?;

        let mut font_system = font_system.lock().map_err(|_| {
            internal_error!("Generate-Glyph-Atlas: the font system mutex was poisoned")
        })?;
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
            let ox = allocation.rectangle.min.x + 1;
            let oy = allocation.rectangle.min.y + 1;

            let bytes_per_pixel: usize = match image.content {
                cosmic_text::SwashContent::Color => 4,
                cosmic_text::SwashContent::SubpixelMask => 3,
                cosmic_text::SwashContent::Mask => 1,
            };
            for y in 0..height {
                for x in 0..width {
                    let i = (y as usize * width as usize + x as usize) * bytes_per_pixel;
                    let color = match image.content {
                        // RGBA, 4 bytes per pixel.
                        cosmic_text::SwashContent::Color => image::Rgba([
                            image.data[i],
                            image.data[i + 1],
                            image.data[i + 2],
                            image.data[i + 3],
                        ]),
                        // RGB subpixel, averaged to a single alpha.
                        cosmic_text::SwashContent::SubpixelMask => {
                            let r = image.data[i];
                            let g = image.data[i + 1];
                            let b = image.data[i + 2];
                            let avg = ((r as u16 + g as u16 + b as u16) / 3) as u8;
                            image::Rgba([255, 255, 255, avg])
                        }
                        // A single alpha byte.
                        cosmic_text::SwashContent::Mask => {
                            image::Rgba([255, 255, 255, image.data[i]])
                        }
                    };
                    atlas.put_pixel((ox + x) as u32, (oy + y) as u32, color);
                }
            }

            // UVs of the actual glyph area (inside the padding).
            glyph_infos.insert(
                glyph.cache_key,
                GlyphInfo {
                    uv: [
                        ox as f32 / ATLAS_SIZE as f32,
                        oy as f32 / ATLAS_SIZE as f32,
                        (ox + width) as f32 / ATLAS_SIZE as f32,
                        (oy + height) as f32 / ATLAS_SIZE as f32,
                    ],
                    left: image.placement.left,
                    top: image.placement.top,
                    width: image.placement.width,
                    height: image.placement.height,
                },
            );
        }

        let atlas_image = ImageData::from_cpu(
            ctx.output_key(0),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(atlas))),
            ColorSpace::LinearRgb,
        );

        // In `GlyphAtlasOutputs` field order - the compiler-side struct is the
        // mirror of this list, and `runtime` cannot see it to check.
        Ok(vec![
            Data::Image(atlas_image),
            Data::GlyphInfoMap(Arc::new(glyph_infos)),
        ])
    }
}
