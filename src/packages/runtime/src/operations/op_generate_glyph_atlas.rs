use crate::prelude::*;
use std::sync::Arc;
use crate::image_data::{ImageData, CpuImage, ColorSpace};

#[derive(Debug, Clone)]
pub struct OpGenerateGlyphAtlasDesc {
    pub label: Option<String>,
    pub font_system: InputPin<crate::prelude::Data>,
    pub layout: InputPin<crate::prelude::Data>,
}

impl OpGenerateGlyphAtlasDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.font_system.from, self.layout.from]
    }
}

pub struct OpGenerateGlyphAtlas {
    desc: OpGenerateGlyphAtlasDesc,
    allocator: etagere::AtlasAllocator,
    image: image::RgbaImage,
    swash_cache: cosmic_text::SwashCache,
    pub uv_map: std::collections::HashMap<cosmic_text::CacheKey, crate::prelude::GlyphInfo>,
    last_atlas_data: Option<ImageData>,
}

const ATLAS_SIZE: i32 = 1024;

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
            uv_map: std::collections::HashMap::new(),
            last_atlas_data: None,
        }
    }
}

impl Operation for OpGenerateGlyphAtlas {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("GenerateGlyphAtlas")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let font_system_data = ctx.resolve_data(self.desc.font_system.from)?;
        let layout_data = ctx.resolve_data(self.desc.layout.from)?;

        let font_system_arc = match font_system_data {
            Data::FontSystem(fs) => fs,
            _ => return Err("OpGenerateGlyphAtlas: Expected FontSystem input".into()),
        };
        let layout = match layout_data {
            Data::TextLayout(l) => l,
            _ => return Err("OpGenerateGlyphAtlas: Expected TextLayout input".into()),
        };

        let mut font_system = font_system_arc.lock().unwrap();
        let mut is_dirty = false;

        for glyph in &layout.glyphs {
            if !self.uv_map.contains_key(&glyph.cache_key) {
                // Rasterize
                if let Some(image) = self.swash_cache.get_image_uncached(&mut font_system, glyph.cache_key) {
                    let width = image.placement.width as i32;
                    let height = image.placement.height as i32;
                    
                    if width > 0 && height > 0 {
                        // Add 1px padding around each glyph to prevent linear-filter bleed.
                        let padded_w = width + 2;
                        let padded_h = height + 2;

                        // Allocate in atlas (with padding)
                        if let Some(allocation) = self.allocator.allocate(etagere::size2(padded_w, padded_h)) {
                            let rect = allocation.rectangle;
                            // The actual glyph pixels start 1px inside the allocation.
                            let ox = rect.min.x + 1;
                            let oy = rect.min.y + 1;
                            
                            // Copy pixels, handling different content types.
                            let bytes_per_pixel: usize = match image.content {
                                cosmic_text::SwashContent::Color => 4,
                                cosmic_text::SwashContent::SubpixelMask => 3,
                                _ => 1, // Mask
                            };

                            for y in 0..height {
                                for x in 0..width {
                                    let i = (y as usize * width as usize + x as usize) * bytes_per_pixel;
                                    let color = match image.content {
                                        cosmic_text::SwashContent::Color => {
                                            // RGBA, 4 bytes per pixel
                                            image::Rgba([
                                                image.data[i],
                                                image.data[i + 1],
                                                image.data[i + 2],
                                                image.data[i + 3],
                                            ])
                                        }
                                        cosmic_text::SwashContent::SubpixelMask => {
                                            // RGB subpixel, average to single alpha
                                            let r = image.data[i];
                                            let g = image.data[i + 1];
                                            let b = image.data[i + 2];
                                            let avg = ((r as u16 + g as u16 + b as u16) / 3) as u8;
                                            image::Rgba([255, 255, 255, avg])
                                        }
                                        _ => {
                                            // Mask: single alpha byte
                                            image::Rgba([255, 255, 255, image.data[i]])
                                        }
                                    };
                                    self.image.put_pixel((ox + x) as u32, (oy + y) as u32, color);
                                }
                            }

                            // Calculate UVs for the actual glyph area (inside the padding).
                            let u0 = ox as f32 / ATLAS_SIZE as f32;
                            let v0 = oy as f32 / ATLAS_SIZE as f32;
                            let u1 = (ox + width) as f32 / ATLAS_SIZE as f32;
                            let v1 = (oy + height) as f32 / ATLAS_SIZE as f32;

                            self.uv_map.insert(glyph.cache_key, crate::prelude::GlyphInfo {
                                uv: [u0, v0, u1, v1],
                                left: image.placement.left,
                                top: image.placement.top,
                                width: image.placement.width,
                                height: image.placement.height,
                            });
                            is_dirty = true;
                        } else {
                            tracing::warn!("Text Atlas is full! Need to handle atlas resizing.");
                        }
                    }
                }
            }
        }

        if is_dirty || self.last_atlas_data.is_none() {
            let cpu_image = CpuImage(Arc::new(image::DynamicImage::ImageRgba8(self.image.clone())));
            self.last_atlas_data = Some(ImageData::from_cpu(cpu_image, ColorSpace::LinearRgb, crate::prelude::DataOwnership::WontChange));
        }

        let metadata = crate::prelude::GlyphAtlasData {
            image: self.last_atlas_data.as_ref().unwrap().clone(),
            glyph_infos: self.uv_map.clone(),
        };

        Ok(Data::GlyphAtlas(Arc::new(metadata)))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
