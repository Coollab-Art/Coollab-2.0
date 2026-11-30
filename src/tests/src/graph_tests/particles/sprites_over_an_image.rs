//! `HirParticleSprites`' image composited over the test pattern, as a layer is over the one below:
//! the pattern shows through between the disks, where the sprites' image is transparent. The
//! opaque disk on the right hides it, white. The two half-opaque disks on the left show it dimmed
//! under their light, and where they overlap their light adds up, brighter, the pattern dimmed
//! again.

use crate::Result;
use crate::graph_tests::load_horizontal_pattern;
use compiler::gpu_helpers::{HirFullscreenPass, HirInitialColorAttachment, TextureReads};
use compiler::hir_graph::*;
use compiler::image::ADDED_LIGHT_ENCODING;
use compiler::ir::*;
use compiler::particles::{HirParticleSprites, SpriteShape};
use compiler::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::texture_format_of;
use slots::prelude::*;
use slots::{Accepts, ElementRole, Member, Role, SlotType, Table, ValueType};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let pattern = load_horizontal_pattern(&mut graph);
    let (disks, table) = disks(&mut graph)?;
    let sprites = {
        let mut sprites = HirParticleSprites::new(table)?;
        sprites.particles.connect(disks)?;
        sprites
            .hardness
            .connect(graph.add_node(HirConstant::new(HirParticleSprites::DEFAULT_HARDNESS)));
        sprites
            .shape
            .connect(graph.add_node(HirConstant::new(SpriteShape::default())));
        graph.add_node(sprites)
    };
    let sprites_over_pattern = over(&mut graph, sprites, pattern)?;
    graph.set_output(sprites_over_pattern);
    Ok(Box::new(graph))
}

/// `top` over `below`, both read with premultiplied alpha: `top + below * (1 - top.a)`.
fn over(
    graph: &mut HirGraph,
    top: OutputPin<DtyColorImage>,
    below: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let attachment = {
        let mut attachment = HirInitialColorAttachment::new(ADDED_LIGHT_ENCODING)?;
        attachment.size.connect(graph.render_size());
        attachment
            .clear_color
            .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(attachment)
    };
    let accepts = || Accepts::only(ADDED_LIGHT_ENCODING);
    let mut pass = HirFullscreenPass::new(
        OVER_WGSL,
        texture_format_of(&ADDED_LIGHT_ENCODING)?,
        TextureReads::ByName(vec![
            ("top".to_owned(), accepts()),
            ("below".to_owned(), accepts()),
        ]),
    )?;
    pass.label = Some("over".into());
    pass.color_attachment.connect(attachment);
    pass.input_pin("top")?.connect(top)?;
    pass.input_pin("below")?.connect(below)?;
    Ok(graph.add_node(pass))
}

/// `CSV` parsed into a Table, its columns playing the roles they are named after, and its type.
fn disks(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |role: ElementRole, value_type| -> Result<Member> {
        Ok(Member {
            id: role.slot_id(),
            slot_type: SlotType::column_of(value_type),
            role: Some(Role::Element(role)),
        })
    };
    let table = Table::new(
        vec![
            column(ElementRole::Position, ValueType::Vector2)?,
            column(ElementRole::Size, ValueType::Vector2)?,
            column(ElementRole::Opacity, ValueType::Number)?,
        ],
        vec![],
    )?;
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

// The image spans -1 to 1 vertically, and wider horizontally. Every value is exact in 32 bits.
const CSV: &str = r"position_x,position_y,size_x,size_y,opacity
-0.75,0.0,0.75,0.75,0.5
-0.375,0.0,0.75,0.75,0.5
0.75,0.0,0.75,0.75,1.0
";

const OVER_WGSL: &str = r"
@group(0) @binding(0) var top: texture_2d<f32>;
@group(0) @binding(1) var below: texture_2d<f32>;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let top_color = textureLoad(top, vec2<i32>(position.xy), 0);
    // `below` stretched to `top`'s size, nearest.
    let scale = vec2f(textureDimensions(below)) / vec2f(textureDimensions(top));
    let below_color = textureLoad(below, vec2<i32>(position.xy * scale), 0);
    return top_color + below_color * (1.0 - top_color.a);
}
";
