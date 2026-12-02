use crate::index_buffer_data::IndexBufferData;
use crate::prelude::*;
use crate::text_data::{GlyphInfoMap, TextLayoutData};
use crate::vertex_buffer_data::VertexBufferData;
use slots::prelude::ColorValue;
use utils::ImageSize;

/// Turns a shaped layout plus the atlas's uv rects into the geometry a render
/// pass draws: one textured quad per glyph, centered in the canvas, with each
/// glyph's translation / scale / rotation baked into its vertex positions.
///
/// Writes `[position.xy, uv.xy, color.rgba]` per vertex, the colour in
/// `color_encoding`, which its vertex shader declares. That interleaving is the
/// one thing tying this op to its shader, and nothing checks it at build time, so
/// a test in `compiler`'s `text/render_text` pins the layout both sides assume.
/// See `164-Text Rendering as IR Nodes.md`.
// TODO(Text) the per-glyph transforms are baked on the CPU, so an animating
// glyph re-uploads its quad every frame. Instancing (one quad plus a per-glyph
// transform attribute) would fix that if glyph counts ever hurt; the shader is a
// passthrough today precisely because nothing needs it yet.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpTextMesher {
    pub layout: InputPin<DtyTextLayout>,
    pub glyph_info: InputPin<DtyGlyphInfoMap>,
    /// The canvas the text is centered in. Fed by the render size parameter - an op never
    /// reads the render size ambiently.
    pub render_size: InputPin<DtyImageSize>,
    /// What the vertex shader reads a glyph's colour as.
    pub color_encoding: Encoding,
}

impl Execute for OpTextMesher {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let layout = ctx.resolve(&self.layout)?;
        let glyph_info = ctx.resolve(&self.glyph_info)?;
        let render_size = ctx.resolve(&self.render_size)?.0;

        let color = EncodingConversion::between(&ColorValue::ENCODING, &self.color_encoding)?;
        let (vertices, indices) = build_geometry(&layout, &glyph_info, render_size, &color)?;

        let vertex_buffer =
            ctx.upload_buffer(wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(&vertices))?;
        let index_buffer =
            ctx.upload_buffer(wgpu::BufferUsages::INDEX, bytemuck::cast_slice(&indices))?;

        // In `TextMesherOutputs` field order - the compiler-side struct is the
        // mirror of this list, and `runtime` cannot see it to check.
        Ok(ExecuteOutcome::Ready(vec![
            Data::VertexBuffer(VertexBufferData {
                buffer: vertex_buffer,
                element_count: (vertices.len() / FLOATS_PER_VERTEX) as u32,
            }),
            Data::IndexBuffer(IndexBufferData {
                buffer: index_buffer,
                index_count: indices.len() as u32,
                format: wgpu::IndexFormat::Uint32,
            }),
        ]))
    }
}

impl OpTraits for OpTextMesher {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || {
            Some(vec![
                DtyVertexBuffer::data_type(),
                DtyIndexBuffer::data_type(),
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

/// `[position.xy, uv.xy, color.rgba]`.
const FLOATS_PER_VERTEX: usize = 8;

/// The quads, in clip space, each glyph's colour, a `ColorValue`'s, converted
/// by `color`. A free function so the whole mapping is testable without a GPU.
///
/// Always `u32` indices, whatever the glyph count - see
/// `164-Text Rendering as IR Nodes.md`.
fn build_geometry(
    layout: &TextLayoutData,
    glyph_info: &GlyphInfoMap,
    render_size: ImageSize,
    color: &EncodingConversion,
) -> Result<(Vec<f32>, Vec<u32>)> {
    let canvas_width = render_size.width().max(1) as f32;
    let canvas_height = render_size.height().max(1) as f32;
    // Center the laid-out text in the canvas.
    let offset_x = (canvas_width - layout.size[0]) / 2.0;
    let offset_y = (canvas_height - layout.size[1]) / 2.0;
    let to_clip_x = |x: f32| ((x + offset_x) / canvas_width) * 2.0 - 1.0;
    // Y is flipped in clip space (top = +1, bottom = -1).
    let to_clip_y = |y: f32| 1.0 - ((y + offset_y) / canvas_height) * 2.0;

    let mut vertices = Vec::with_capacity(layout.glyphs.len() * 4 * FLOATS_PER_VERTEX);
    let mut indices = Vec::with_capacity(layout.glyphs.len() * 6);
    for glyph in &layout.glyphs {
        // A glyph the atlas holds no entry for was never rasterized (a space, or
        // one the rasterizer skipped), so there is nothing to draw.
        let Some(info) = glyph_info.get(&glyph.cache_key) else {
            continue;
        };
        // glyphon's formula: x = physical_x + placement.left,
        //                    y = line_y + physical_y - placement.top
        let left = glyph.physical_x + info.left as f32;
        let top = glyph.line_y + glyph.physical_y - info.top as f32;
        let width = info.width as f32;
        let height = info.height as f32;
        if width <= 0.0 || height <= 0.0 {
            continue;
        }

        // Scale, then rotate, about the glyph's own center, then translate.
        let center_x = left + width / 2.0;
        let center_y = top + height / 2.0;
        let (sin_rotation, cos_rotation) = glyph.rotation.sin_cos();
        let transform = |x: f32, y: f32| -> (f32, f32) {
            let scaled_x = (x - center_x) * glyph.scale[0];
            let scaled_y = (y - center_y) * glyph.scale[1];
            (
                scaled_x * cos_rotation - scaled_y * sin_rotation + center_x + glyph.translation[0],
                scaled_x * sin_rotation + scaled_y * cos_rotation + center_y + glyph.translation[1],
            )
        };

        let glyph_color = color.applied_to_channels(glyph.color)?;
        let base_index = (vertices.len() / FLOATS_PER_VERTEX) as u32;
        // Two triangles over the corners in top-left, bottom-left, bottom-right,
        // top-right order; `info.uv` is `[u0, v0, u1, v1]`.
        for ((x, y), uv) in [
            (transform(left, top), [info.uv[0], info.uv[1]]),
            (transform(left, top + height), [info.uv[0], info.uv[3]]),
            (
                transform(left + width, top + height),
                [info.uv[2], info.uv[3]],
            ),
            (transform(left + width, top), [info.uv[2], info.uv[1]]),
        ] {
            vertices.extend_from_slice(&[to_clip_x(x), to_clip_y(y)]);
            vertices.extend_from_slice(&uv);
            vertices.extend_from_slice(&glyph_color);
        }
        indices.extend_from_slice(&[
            base_index,
            base_index + 1,
            base_index + 2,
            base_index,
            base_index + 2,
            base_index + 3,
        ]);
    }
    Ok((vertices, indices))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_data::{GlyphInfo, TextGlyph};

    fn cache_key() -> cosmic_text::CacheKey {
        cosmic_text::CacheKey {
            font_id: cosmic_text::fontdb::ID::dummy(),
            glyph_id: 0,
            font_size_bits: 16.0f32.to_bits(),
            font_weight: cosmic_text::Weight::NORMAL,
            x_bin: cosmic_text::SubpixelBin::Zero,
            y_bin: cosmic_text::SubpixelBin::Zero,
            flags: cosmic_text::CacheKeyFlags::empty(),
        }
    }

    fn one_glyph_layout() -> TextLayoutData {
        TextLayoutData {
            glyphs: vec![TextGlyph {
                physical_x: 0.0,
                physical_y: 0.0,
                line_y: 0.0,
                cache_key: cache_key(),
                translation: [0.0, 0.0],
                scale: [1.0, 1.0],
                rotation: 0.0,
                color: [1.0, 1.0, 1.0, 1.0],
            }],
            size: [10.0, 20.0],
        }
    }

    fn atlas_holding_the_glyph() -> GlyphInfoMap {
        let mut glyph_info = GlyphInfoMap::new();
        glyph_info.insert(
            cache_key(),
            GlyphInfo {
                uv: [0.0, 0.0, 0.5, 0.5],
                left: 0,
                top: 0,
                width: 10,
                height: 20,
            },
        );
        glyph_info
    }

    /// One untransformed glyph on a canvas its own size fills the clip-space
    /// square exactly - which pins the centering offset, the Y flip and the
    /// corner order all at once.
    #[test]
    fn one_glyph_maps_to_a_full_clip_space_quad() {
        let (vertices, indices) = build_geometry(
            &one_glyph_layout(),
            &atlas_holding_the_glyph(),
            ImageSize::new(10, 20).unwrap(),
            &EncodingConversion::Unchanged,
        )
        .unwrap();

        assert_eq!(vertices.len(), 4 * FLOATS_PER_VERTEX);
        let positions: Vec<(f32, f32)> = vertices
            .chunks(FLOATS_PER_VERTEX)
            .map(|vertex| (vertex[0], vertex[1]))
            .collect();
        assert_eq!(
            positions,
            vec![(-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (1.0, 1.0)]
        );
        assert_eq!(indices, vec![0, 1, 2, 0, 2, 3]);
    }

    /// A glyph the atlas never rasterized contributes nothing, rather than
    /// sampling whatever uv rect happens to be there.
    #[test]
    fn a_glyph_missing_from_the_atlas_is_skipped() {
        let (vertices, indices) = build_geometry(
            &one_glyph_layout(),
            &GlyphInfoMap::new(),
            ImageSize::new(10, 20).unwrap(),
            &EncodingConversion::Unchanged,
        )
        .unwrap();
        assert!(vertices.is_empty());
        assert!(indices.is_empty());
    }

    /// Empty text draws nothing - the pass still runs, so its target is cleared.
    #[test]
    fn an_empty_layout_yields_empty_buffers() {
        let layout = TextLayoutData {
            glyphs: Vec::new(),
            size: [0.0, 0.0],
        };
        let (vertices, indices) = build_geometry(
            &layout,
            &GlyphInfoMap::new(),
            ImageSize::new(64, 64).unwrap(),
            &EncodingConversion::Unchanged,
        )
        .unwrap();
        assert!(vertices.is_empty());
        assert!(indices.is_empty());
    }
}
