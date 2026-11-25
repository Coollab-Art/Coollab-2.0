//! `columns_positioning_discs`'s Table cut to its first two rows by a
//! DataNode built against whatever Table it is given (`DtnKeepFirstRows`):
//! only the sun and the moon are drawn, from columns of the same type, the
//! text column cut along with the others.

use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use compiler::ir::*;
use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use compiler::table::DtnKeepFirstRows;
use slots::prelude::IntegerValue;
use slots::{Bundle, Member, SlotId, SlotType, Table, TypeKind};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (table, table_type) = table(&mut graph)?;
    let first_rows = {
        let mut first_rows = DtnKeepFirstRows::new(table_type.clone());
        first_rows.table.connect(table)?;
        first_rows
            .count
            .connect(graph.add_node(DtnConstant::new(IntegerValue(2))));
        graph.add_node(first_rows)
    };
    let render_size = graph.render_size();
    let discs = {
        let mut pass = DtnAllInOneComputePass::new(DRAW_WGSL, TextureReads::NONE)?;
        pass.output_size()?.connect(render_size);
        one_invocation_per_pixel(&mut graph, &mut pass, render_size);
        for (binding, column) in [("xs", "x"), ("ys", "y"), ("radii", "radius")] {
            let mut member =
                DtnBundleMember::new(Bundle::clone(&table_type), &SlotId::new(column)?)?;
            member.bundle.connect(first_rows.clone())?;
            pass.input_pin(binding)?.connect(graph.add_node(member))?;
        }
        graph.add_node(pass)
    };
    graph.set_output(discs.output_pin_named("image")?);
    Ok(Box::new(graph))
}

/// `CSV` parsed into a Table, and its type.
fn table(graph: &mut DataGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, kind| -> Result<Member> {
        Ok(Member {
            id: SlotId::new(id)?,
            slot_type: SlotType::column_of(kind),
            role: None,
        })
    };
    let table_type = Table::new(
        vec![
            column("name", TypeKind::Text)?,
            column("x", TypeKind::Number)?,
            column("y", TypeKind::Number)?,
            column("radius", TypeKind::Integer)?,
        ],
        vec![],
    )?;
    let mut parse = DtnParseCsv::new(table_type.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table_type))
}

const CSV: &str = r"name,x,y,radius
sun,0.25,0.3,20
moon,0.7,0.25,9
star,0.5,0.7,5
comet,0.85,0.75,13
";

const DRAW_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> xs: array<f32>;
@group(0) @binding(1) var<storage, read> ys: array<f32>;
@group(0) @binding(2) var<storage, read> radii: array<i32>;
@group(0) @binding(3) var image: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let pixel = vec2f(id.xy) + 0.5;
    let count = arrayLength(&xs);
    var gray = 0.0;
    for (var row = 0u; row < count; row++) {
        let center = vec2f(xs[row], ys[row]) * vec2f(size);
        if distance(pixel, center) < f32(radii[row]) {
            gray = f32(row + 1u) / f32(count);
        }
    }
    textureStore(image, id.xy, vec4f(gray, gray, gray, 1.0));
}
";
