use crate::image_data::{ColorSpace, CpuImage, ImageData};
use crate::prelude::*;

#[derive(Debug, Clone)]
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

pub struct OpGenerateGlyphAtlas {
    desc: OpGenerateGlyphAtlasDesc,
    // The atlas accumulates across frames: a glyph is rasterized and packed
    // once, then reused as long as this op lives.
    allocator: etagere::AtlasAllocator,
    image: image::RgbaImage,
    swash_cache: cosmic_text::SwashCache,
    glyph_infos: GlyphInfoMap,
    last_atlas_data: Option<ImageData>,
}

impl std::fmt::Debug for OpGenerateGlyphAtlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpGenerateGlyphAtlas")
            .field("desc", &self.desc)
            .finish()
    }
}

impl OpGenerateGlyphAtlas {
    pub fn new(desc: &OpGenerateGlyphAtlasDesc) -> Self {
        Self {
            desc: desc.clone(),
            allocator: etagere::AtlasAllocator::new(etagere::size2(ATLAS_SIZE, ATLAS_SIZE)),
            image: image::RgbaImage::new(ATLAS_SIZE as u32, ATLAS_SIZE as u32),
            swash_cache: cosmic_text::SwashCache::new(),
            glyph_infos: GlyphInfoMap::new(),
            last_atlas_data: None,
        }
    }
}

impl Operation for OpGenerateGlyphAtlas {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("Generate Glyph Atlas")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let font_system = ctx.resolve_font_system(self.desc.font_system.from)?;
        let layout = ctx.resolve_text_layout(self.desc.layout.from)?;

        let mut font_system = font_system
            .lock()
            .map_err(|_| "Generate-Glyph-Atlas: the font system mutex was poisoned")?;
        let mut is_dirty = false;

        for glyph in &layout.glyphs {
            if self.glyph_infos.contains_key(&glyph.cache_key) {
                continue;
            }
            let Some(image) = self
                .swash_cache
                .get_image_uncached(&mut font_system, glyph.cache_key)
            else {
                continue;
            };
            let width = image.placement.width as i32;
            let height = image.placement.height as i32;
            if width <= 0 || height <= 0 {
                continue;
            }

            // 1px padding around each glyph prevents linear-filter bleed.
            let allocation = self
                .allocator
                .allocate(etagere::size2(width + 2, height + 2))
                .ok_or(
                    // TODO(Text) grow the atlas (or add a second one) instead of erroring.
                    "The glyph atlas is full - use fewer distinct glyph sizes/styles, or reduce the font size",
                )?;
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
                    self.image
                        .put_pixel((ox + x) as u32, (oy + y) as u32, color);
                }
            }

            // UVs of the actual glyph area (inside the padding).
            self.glyph_infos.insert(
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
            is_dirty = true;
        }

        let atlas_image = match (&self.last_atlas_data, is_dirty) {
            (Some(image), false) => image.clone(),
            _ => {
                let cpu_image = CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
                    self.image.clone(),
                )));
                let image = ImageData::from_cpu(cpu_image, ColorSpace::LinearRgb);
                self.last_atlas_data = Some(image.clone());
                image
            }
        };

        // In `GlyphAtlasOutputs` field order - the compiler-side struct is the
        // mirror of this list, and `runtime` cannot see it to check.
        Ok(vec![
            Data::Image(atlas_image),
            Data::GlyphInfoMap(Arc::new(self.glyph_infos.clone())),
        ])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
