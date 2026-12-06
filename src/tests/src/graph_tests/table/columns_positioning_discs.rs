//! A Table's columns feeding a compute pass: each row of an embedded CSV is a
//! disc, at its `x` and `y` (fractions of the image) with its `radius` in
//! pixels, gray the brighter the later its row. A Table's numbers are 64-bit
//! and the shader's arrays 32-bit, so each column is narrowed while it is
//! uploaded: read as stored, the 64-bit bits would put the discs at
//! nonsense positions and give every other one no radius. The `name` column,
//! of text, is loaded with the others and read by nothing.

use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::gpu_helpers::{HirAllInOneComputePass, TextureReads};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::{OutputPin, TypedAtConstruction};
use slots::{Bundle, Encoding, Member, SlotId, SlotType, Table, ValueType};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (table, table_type) = table(&mut graph)?;
    let render_size = graph.render_size();
    let discs = {
        let mut pass = HirAllInOneComputePass::new(
            DRAW_WGSL,
            TextureReads::NONE,
            &[("image", Encoding::SRGB_STRAIGHT_IN_RANGE)],
        )?;
        pass.output_size()?.connect(render_size);
        one_invocation_per_pixel(&mut graph, &mut pass, render_size);
        for (binding, column) in [("xs", "x"), ("ys", "y"), ("radii", "radius")] {
            let mut member =
                HirBundleMember::new(Bundle::clone(&table_type), &SlotId::new(column)?)?;
            member.bundle.connect(table.clone())?;
            pass.input_pin(binding)?.connect(graph.add_node(member))?;
        }
        graph.add_node(pass)
    };
    graph.set_output(discs.output_pin_named("image")?);
    Ok(Box::new(graph))
}

/// `CSV` parsed into a Table, and its type.
fn table(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, value_type| -> Result<Member> {
        Ok(Member {
            id: SlotId::new(id)?,
            slot_type: SlotType::column_of(value_type),
            role: None,
        })
    };
    let table_type = Table::new(
        vec![
            column("name", ValueType::Text)?,
            column("x", ValueType::Number)?,
            column("y", ValueType::Number)?,
            column("radius", ValueType::Integer)?,
        ],
        vec![],
    )?;
    let mut parse = HirParseCsv::new(table_type.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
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
