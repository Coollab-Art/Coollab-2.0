//! The hardness of the Disk a particle scene's Sprites draw by default (`particle_shape_drawing`),
//! the root's input each variant gives: at 0 each disk fades from its centre to its edge, at 1 it
//! is solid up to its edge, anti-aliased over about a pixel.
//! The disks range from a few pixels to a quarter of the image's height across, so both the
//! smallest and the largest show the difference; the two overlapping ones add up their light.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    DEFAULT_SPRITE_HARDNESS, HirParticleSprites, ParticleShape, particle_shape_drawing,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::prelude::*;
use slots::{EditingSpec, ElementRole, Member, Role, SlotType, Table, ValueType};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let hardness = graph.add_parameter_with_default::<DtyPercentage>(
        "hardness",
        Value::Percentage(DEFAULT_SPRITE_HARDNESS),
        EditingSpec::default(),
    );
    let (points, table) = points(&mut graph)?;
    let sprites = {
        let mut sprites = HirParticleSprites::new(table)?;
        sprites.particles.connect(points)?;
        let mut disk = particle_shape_drawing()?;
        let shape = graph.add_node(HirConstant::new(IntegerValue(i64::from(
            ParticleShape::Disk.index(),
        ))));
        disk.input_pin("shape")?.connect(shape)?;
        disk.input_pin("hardness")?.connect(hardness)?;
        sprites.sprite.connect(graph.add_node(disk))?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// `CSV` parsed into a Table, its columns playing the roles they are named after, and its type.
fn points(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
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
const CSV: &str = r"position_x,position_y,size_x,size_y
-0.75,0.375,1.0,1.0
0.25,0.5,0.5,0.5
0.625,0.5,0.5,0.5
0.25,-0.5,0.25,0.25
0.75,-0.5,0.125,0.125
1.0,-0.5,0.0625,0.0625
-0.875,-0.625,0.375,0.375
";
