//! A Table's points kept inside a circle by a compute pass appending each one it keeps through an
//! atomic count (`HirAllInOneComputePass::buffer_counted_by`): a Table whose rows only the GPU
//! counts, drawn as sprites by an indirect draw of that count. Four of the eight points are kept,
//! the four within 0.6 of the centre. The kept columns are as long as the Table, their slots past
//! the count at the centre, with the sizes of the Table's last rows: a draw of every slot would
//! add disks at the centre of the image, where no point is.

use crate::Result;
use compiler::gpu_helpers::{HirAllInOneComputePass, TextureReads};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::HirParticleSprites;
use compiler::particles::{ParticleShape, add_particle_shape_drawing};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use compiler::table::HirRowCount;
use slots::prelude::*;
use slots::{Bundle, ElementRole, Encoding, FloatWidth, IntWidth, Member, Role, SlotId, SlotType};
use slots::{Table, ValueType};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (points, table) = points(&mut graph)?;
    let kept = kept_in_a_circle(&mut graph, points, &table)?;
    let sprites = {
        let mut sprites = HirParticleSprites::new(table)?;
        sprites.particles.connect(kept)?;
        sprites
            .sprite
            .connect(add_particle_shape_drawing(&mut graph, ParticleShape::Disk)?)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// The rows of `points`, a Table of type `table`, whose `position` is within 0.6 of the centre,
/// in the order the GPU appends them: a Table of the same type, its rows counted on the GPU.
pub(super) fn kept_in_a_circle(
    graph: &mut HirGraph,
    points: OutputPin<TypedAtConstruction>,
    table: &Table,
) -> Result<OutputPin<TypedAtConstruction>> {
    let rows = {
        let mut rows = HirRowCount::new(table.clone())?;
        rows.table.connect(points.clone())?;
        graph.add_node(rows)
    };
    let pass = {
        let mut pass = HirAllInOneComputePass::new(KEEP_WGSL, TextureReads::NONE)?;
        pass.label = Some("kept in a circle".to_owned());
        pass.invocation_count_x.connect(rows);
        for (column, element) in COLUMNS {
            let mut member = HirBundleMember::new(Bundle::clone(table), &SlotId::new(column)?)?;
            member.bundle.connect(points.clone())?;
            let member = graph.add_node(member);
            pass.input_pin(column)?.connect(member.clone())?;
            // What the GPU appends into, as long as the Table: zeros, but for the sizes, the
            // Table's own, so that a slot past the count would be drawn, a disk at the centre.
            let kept = match column {
                "size" => member,
                _ => {
                    let zeroed = HirZeroedBuffer::new(element, BufferLengthSlot::count(rows))?;
                    graph.add_node(zeroed)
                }
            };
            pass.input_pin(&format!("kept_{column}"))?.connect(kept)?;
            pass.buffer_counted_by(&format!("kept_{column}"), "kept_count")?;
        }
        pass.input_pin("kept_count")?
            .connect(graph.add_node(HirConstant::new(IntegerValue(0))))?;
        graph.add_node(pass)
    };
    let mut kept = HirBundle::new(Bundle::clone(table));
    for (column, _) in COLUMNS {
        kept.input_pin(column)?
            .connect(pass.output_pin_named(&format!("kept_{column}"))?)?;
    }
    Ok(graph.add_node(kept))
}

/// Each column of the Table, and what the shader's array of it holds.
const COLUMNS: [(&str, Encoding); 3] = [
    ("position", Encoding::Vector2(FloatWidth::F32)),
    ("size", Encoding::Vector2(FloatWidth::F32)),
    ("element_id", Encoding::Integer(IntWidth::I32)),
];

/// `CSV` parsed into a Table, its columns playing the roles they are named after, and its type.
pub(super) fn points(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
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
            column(ElementRole::Id, ValueType::Integer)?,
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
const CSV: &str = r"position_x,position_y,size_x,size_y,element_id
0.25,0.25,0.25,0.25,10
0.75,0.5,0.25,0.25,20
-0.5,0.125,0.125,0.125,30
-1.0,0.75,0.25,0.25,40
-0.25,-0.375,0.1875,0.1875,50
0.125,-0.875,0.25,0.25,60
0.5,-0.25,0.125,0.125,70
1.25,-0.5,0.25,0.25,80
";

const KEEP_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> position: array<vec2f>;
@group(0) @binding(1) var<storage, read> size: array<vec2f>;
@group(0) @binding(2) var<storage, read> element_id: array<i32>;
@group(0) @binding(3) var<storage, read_write> kept_position: array<vec2f>;
@group(0) @binding(4) var<storage, read_write> kept_size: array<vec2f>;
@group(0) @binding(5) var<storage, read_write> kept_element_id: array<i32>;
@group(0) @binding(6) var<storage, read_write> kept_count: atomic<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&position) || length(position[id.x]) >= 0.6 {
        return;
    }
    let slot = atomicAdd(&kept_count, 1u);
    kept_position[slot] = position[id.x];
    kept_size[slot] = size[id.x];
    kept_element_id[slot] = element_id[id.x];
}
";
