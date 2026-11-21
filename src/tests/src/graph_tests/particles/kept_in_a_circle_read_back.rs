//! `kept_in_a_circle`'s Table, its rows counted on the GPU, read back (`DtnReadBack`), each
//! column with its count, so the CPU then knows how many rows it has: the four points within 0.6
//! of the centre, and none of the slots past the count. The GPU appends them in no fixed order,
//! so the Table is sorted by `element_id` for its CSV to compare.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use compiler::ir::*;
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::table::{DtnRowCount, DtnSortRows};
use slots::prelude::*;
use slots::{Bundle, ElementRole, Encoding, FloatWidth, IntWidth, Member, Role, SlotId, SlotType};
use slots::{Table, TypeKind};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (points, table) = points(&mut graph)?;
    let kept = kept_in_a_circle(&mut graph, points, &table)?;
    let read_back = read_back(&mut graph, kept, &table)?;
    let sorted = {
        let mut sorted = DtnSortRows::new(table);
        sorted.table.connect(read_back)?;
        sorted
            .key
            .connect(graph.add_node(DtnConstant::new(TextValue("element_id".to_owned()))));
        sorted
            .descending
            .connect(graph.add_node(DtnConstant::new(BoolValue(false))));
        graph.add_node(sorted)
    };
    graph.set_output(sorted);
    Ok(Box::new(graph))
}

/// `table`, a Table of type `table_type`, on the CPU: each of its columns read back.
fn read_back(
    graph: &mut DataGraph,
    table: OutputPin<TypedAtConstruction>,
    table_type: &Table,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut read_back = DtnBundle::new(Bundle::clone(table_type));
    for (column, _) in COLUMNS {
        let mut member = DtnBundleMember::new(Bundle::clone(table_type), &SlotId::new(column)?)?;
        member.bundle.connect(table.clone())?;
        let member = graph.add_node(member);
        let mut column_read_back = DtnReadBack::new(member.data_type())?;
        column_read_back.data.connect(member)?;
        read_back
            .input_pin(column)?
            .connect(graph.add_node(column_read_back))?;
    }
    Ok(graph.add_node(read_back))
}

/// The rows of `points`, a Table of type `table`, whose `position` is within 0.6 of the centre,
/// in the order the GPU appends them: a Table of the same type, its rows counted on the GPU.
fn kept_in_a_circle(
    graph: &mut DataGraph,
    points: OutputPin<TypedAtConstruction>,
    table: &Table,
) -> Result<OutputPin<TypedAtConstruction>> {
    let rows = {
        let mut rows = DtnRowCount::new(table.clone())?;
        rows.table.connect(points.clone())?;
        graph.add_node(rows)
    };
    let pass = {
        let mut pass = DtnAllInOneComputePass::new(KEEP_WGSL, TextureReads::NONE)?;
        pass.label = Some("kept in a circle".to_owned());
        pass.invocation_count_x.connect(rows.clone());
        for (column, element) in COLUMNS {
            let mut member = DtnBundleMember::new(Bundle::clone(table), &SlotId::new(column)?)?;
            member.bundle.connect(points.clone())?;
            let member = graph.add_node(member);
            pass.input_pin(column)?.connect(member.clone())?;
            // What the GPU appends into, as long as the Table: zeros, but for the radii, the
            // Table's own, so that a slot past the count would be drawn, a disc at the centre.
            let kept = match column {
                "radius" => member,
                _ => {
                    let mut zeroed = DtnZeroedBuffer::new(element)?;
                    zeroed.length.connect(rows.clone());
                    graph.add_node(zeroed)
                }
            };
            pass.input_pin(&format!("kept_{column}"))?.connect(kept)?;
            pass.count_written_by(&format!("kept_{column}"), "kept_count")?;
        }
        pass.input_pin("kept_count")?
            .connect(graph.add_node(DtnConstant::new(IntegerValue(0))))?;
        graph.add_node(pass)
    };
    let mut kept = DtnBundle::new(Bundle::clone(table));
    for (column, _) in COLUMNS {
        kept.input_pin(column)?
            .connect(pass.output_pin_named(&format!("kept_{column}"))?)?;
    }
    Ok(graph.add_node(kept))
}

/// Each column of the Table, and what the shader's array of it holds.
const COLUMNS: [(&str, Encoding); 3] = [
    ("position", Encoding::Vector2(FloatWidth::F32)),
    ("radius", Encoding::Number(FloatWidth::F32)),
    ("element_id", Encoding::Integer(IntWidth::I32)),
];

/// `CSV` parsed into a Table, its columns playing the roles they are named after, and its type.
fn points(graph: &mut DataGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |role: ElementRole, kind| -> Result<Member> {
        Ok(Member {
            id: role.slot_id(),
            slot_type: SlotType::column_of(kind),
            role: Some(Role::Element(role)),
        })
    };
    let table = Table::new(
        vec![
            column(ElementRole::Position, TypeKind::Vector2)?,
            column(ElementRole::Radius, TypeKind::Number)?,
            column(ElementRole::Id, TypeKind::Integer)?,
        ],
        vec![],
    )?;
    let mut parse = DtnParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

// Every value is exact in 32 bits.
const CSV: &str = r"position_x,position_y,radius,element_id
0.25,0.25,0.125,10
0.75,0.5,0.125,20
-0.5,0.125,0.0625,30
-1.0,0.75,0.125,40
-0.25,-0.375,0.09375,50
0.125,-0.875,0.125,60
0.5,-0.25,0.0625,70
1.25,-0.5,0.125,80
";

const KEEP_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> position: array<vec2f>;
@group(0) @binding(1) var<storage, read> radius: array<f32>;
@group(0) @binding(2) var<storage, read> element_id: array<i32>;
@group(0) @binding(3) var<storage, read_write> kept_position: array<vec2f>;
@group(0) @binding(4) var<storage, read_write> kept_radius: array<f32>;
@group(0) @binding(5) var<storage, read_write> kept_element_id: array<i32>;
@group(0) @binding(6) var<storage, read_write> kept_count: atomic<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&position) || length(position[id.x]) >= 0.6 {
        return;
    }
    let slot = atomicAdd(&kept_count, 1u);
    kept_position[slot] = position[id.x];
    kept_radius[slot] = radius[id.x];
    kept_element_id[slot] = element_id[id.x];
}
";
