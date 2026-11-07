//! Colour emoji wherever egui draws text: labels, buttons, menus, window
//! titles. egui draws every glyph as a white outline, so it can't show a
//! colour emoji. Noto Color Emoji holds only bitmaps, no outlines: as one of
//! egui's fonts it lays an emoji out at its width - a sequence (a flag, a
//! skin tone, a ZWJ family) shaped into one glyph - and draws nothing. Then,
//! before the frame is tessellated, each blank glyph it left gets its bitmap
//! painted over it.

use egui::epaint::{ClippedShape, Shape, TextShape};
use egui::{
    Color32, ColorImage, FontData, Rect, TextureHandle, TextureId, TextureOptions, pos2, vec2,
};
use std::collections::HashMap;

/// Every font family lists it after its own fonts, or its emoji stay blank.
pub const FONT_NAME: &str = "NotoColorEmoji";
static FONT: &[u8] = include_bytes!("../res/fonts/NotoColorEmoji.ttf");

pub fn font_data() -> FontData {
    FontData::from_static(FONT)
}

#[derive(Default)]
pub struct ColorEmoji {
    /// The font's shaping tables, parsed on the first emoji drawn.
    shaper_data: Option<harfrust::ShaperData>,
    /// Each emoji drawn so far, by its text: `None` when the font has no
    /// bitmap for it (a space, a symbol another font drew).
    textures: HashMap<String, Option<TextureHandle>>,
}

impl ColorEmoji {
    /// `shapes` with each emoji's bitmap right after the text it is in, so
    /// it is drawn above that text and below whatever covers it. A texture
    /// created for an emoji drawn for the first time is added to
    /// `textures_delta`, which is uploaded before this frame is painted.
    /// Why this way: `205-Colour Emoji.md`.
    pub fn paint_over(
        &mut self,
        ctx: &egui::Context,
        mut shapes: Vec<ClippedShape>,
        textures_delta: &mut egui::TexturesDelta,
    ) -> Vec<ClippedShape> {
        // Most frames have no emoji: those keep their shapes as they are.
        let mut emoji_after = Vec::new();
        let mut cluster = String::new();
        for (index, clipped) in shapes.iter().enumerate() {
            let mut emoji = Vec::new();
            self.collect_emoji(ctx, &clipped.shape, &mut emoji, &mut cluster);
            if !emoji.is_empty() {
                emoji_after.push((index, clipped.clip_rect, emoji));
            }
        }
        textures_delta.append(ctx.tex_manager().write().take_delta());
        // From the last, so the indices still to come stay valid.
        for (index, clip_rect, emoji) in emoji_after.into_iter().rev() {
            shapes.splice(
                index + 1..index + 1,
                emoji
                    .into_iter()
                    .map(|shape| ClippedShape { clip_rect, shape }),
            );
        }
        shapes
    }

    fn collect_emoji(
        &mut self,
        ctx: &egui::Context,
        shape: &Shape,
        emoji: &mut Vec<Shape>,
        cluster: &mut String,
    ) {
        match shape {
            Shape::Text(text) => self.collect_text_emoji(ctx, text, emoji, cluster),
            Shape::Vec(shapes) => {
                for shape in shapes {
                    self.collect_emoji(ctx, shape, emoji, cluster);
                }
            }
            _ => {}
        }
    }

    fn collect_text_emoji(
        &mut self,
        ctx: &egui::Context,
        text: &TextShape,
        emoji: &mut Vec<Shape>,
        cluster: &mut String,
    ) {
        // TODO(UI) rotated text keeps its blank emoji: nothing rotates text
        // today.
        if text.angle != 0.0 {
            return;
        }
        let tint = Color32::WHITE.gamma_multiply(text.opacity_factor);
        for placed in &text.galley.rows {
            let glyphs = &placed.row.glyphs;
            for (index, glyph) in glyphs.iter().enumerate() {
                if !glyph.uv_rect.is_nothing()
                    || glyph.advance_width <= 0.0
                    || glyph.chr.is_ascii()
                    || glyph.chr.is_whitespace()
                {
                    continue;
                }
                // A sequence shaped into one glyph: the characters after the
                // first are zero-width continuations.
                cluster.clear();
                cluster.push(glyph.chr);
                cluster.extend(
                    glyphs[index + 1..]
                        .iter()
                        .take_while(|next| next.advance_width == 0.0)
                        .map(|next| next.chr),
                );
                let Some((texture_id, [width, height])) = self.texture(ctx, cluster) else {
                    continue;
                };
                let logical = glyph.logical_rect();
                let size = vec2(
                    glyph.advance_width,
                    glyph.advance_width * height as f32 / width as f32,
                );
                let center = text.pos + placed.pos.to_vec2() + logical.center().to_vec2();
                emoji.push(Shape::image(
                    texture_id,
                    Rect::from_center_size(center, size),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    tint,
                ));
            }
        }
    }

    /// The emoji's texture and its size, created the first time it is drawn.
    fn texture(&mut self, ctx: &egui::Context, cluster: &str) -> Option<(TextureId, [usize; 2])> {
        if !self.textures.contains_key(cluster) {
            let texture = self.bitmap(cluster).map(|image| {
                ctx.load_texture(
                    format!("emoji {cluster}"),
                    image,
                    TextureOptions {
                        mipmap_mode: Some(egui::TextureFilter::Linear),
                        ..TextureOptions::LINEAR
                    },
                )
            });
            self.textures.insert(cluster.to_owned(), texture);
        }
        let texture = self.textures.get(cluster)?.as_ref()?;
        Some((texture.id(), texture.size()))
    }

    #[cfg(test)]
    pub fn is_painted(&self, emoji: &str) -> bool {
        self.textures.get(emoji).is_some_and(Option::is_some)
    }

    /// The font's bitmap for `cluster`, if it is one emoji the font has.
    fn bitmap(&mut self, cluster: &str) -> Option<ColorImage> {
        // The font is bundled, and a test reads it: this only fails if the
        // file in `res/` is broken, which that test catches.
        let font = skrifa::FontRef::new(FONT).ok()?;
        let shaper_data = self
            .shaper_data
            .get_or_insert_with(|| harfrust::ShaperData::new(&font));
        let mut buffer = harfrust::UnicodeBuffer::new();
        buffer.push_str(cluster);
        buffer.guess_segment_properties();
        let shaped = shaper_data
            .shaper(&font)
            .build()
            .shape(buffer, harfrust::ShapeOptions::new());
        let [glyph] = shaped.glyph_infos() else {
            return None;
        };
        let glyph_id = skrifa::GlyphId::new(glyph.glyph_id);
        if glyph_id == skrifa::GlyphId::NOTDEF {
            return None;
        }
        let strikes = skrifa::bitmap::BitmapStrikes::new(&font);
        let bitmap = strikes.glyph_for_size(skrifa::instance::Size::unscaled(), glyph_id)?;
        let skrifa::bitmap::BitmapData::Png(png) = bitmap.data else {
            return None;
        };
        let image = image::load_from_memory(png).ok()?.into_rgba8();
        Some(ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::commands;
    use crate::test_harness::TestEditor;

    /// The bug report block says "🙏": egui lays it out blank, and it is
    /// painted over.
    #[test]
    fn an_emoji_in_the_ui_is_painted_in_colour() {
        let mut editor = TestEditor::new();
        editor
            .errors
            .report(utils::internal_error!("something of ours broke"), None);
        editor.settle();
        editor.take_error();
        // Painting the window is what paints the emoji.
        editor.run_command(commands::window::Screenshot).unwrap();
        assert!(editor.color_emoji.is_painted("🙏"));
    }

    #[test]
    fn an_emoji_and_a_sequence_each_have_one_bitmap() {
        let mut emoji = ColorEmoji::default();
        assert!(emoji.bitmap("🙏").is_some());
        // A ZWJ family and a flag: several characters, one emoji.
        assert!(emoji.bitmap("👩\u{200d}👩\u{200d}👧").is_some());
        assert!(emoji.bitmap("🇫🇷").is_some());
        assert!(emoji.bitmap("a").is_none());
    }
}
