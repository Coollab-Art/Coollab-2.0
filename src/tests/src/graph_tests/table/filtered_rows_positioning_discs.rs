//! `columns_positioning_discs`'s Table filtered by a HirNode built against
//! whatever Table it is given (`HirFilterRows`), its predicate - reading `x`
//! and `y`, `x` greater than 0.6 - called on each row: only the moon and the comet are drawn,
//! the second and the last of the four rows, so a filter that kept the
//! first rows, or every row, would draw others. Each kept row is gray the
//! brighter the later it is among them, the text column filtered along
//! with the others.

use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::gpu_helpers::{HirAllInOneComputePass, TextureReads};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::table::HirFilterRows;
use compiler::{BoundFunction, Callee};
use runtime::operations::Comparison;
use runtime::operations::prelude::DataType;
use slots::prelude::NumberValue;
use slots::{
    AcceptedEncodings, Bundle, Encoding, InputSlot, InputSlotContract, Interface, LeafType, Member,
    OutputSlot, OutputSlotContract, ProducedEncoding, SlotId, SlotType, Table, ValueType,
};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (table, table_type) = table(&mut graph)?;
    let kept = {
        let mut kept = HirFilterRows::new(table_type.clone(), &x_past_six_tenths(&table_type)?)?;
        kept.table.connect(table)?;
        graph.add_node(kept)
    };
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
            member.bundle.connect(kept.clone())?;
            pass.input_pin(binding)?.connect(graph.add_node(member))?;
        }
        graph.add_node(pass)
    };
    graph.set_output(discs.output_pin_named("image")?);
    Ok(Box::new(graph))
}

/// The predicate: takes a row's `x` and `y`, tells whether `x` is greater than 0.6. It reads
/// both: two unroled Number columns are matched to its inputs in order only where as many inputs
/// read them, else which one it reads would be ambiguous.
fn x_past_six_tenths(table: &Table) -> Result<BoundFunction> {
    let number_input = |id: &str| -> Result<InputSlot> {
        Ok(InputSlot::new(InputSlotContract::new(
            SlotId::new(id)?,
            LeafType::single(ValueType::Number),
            AcceptedEncodings::only(Encoding::Number),
        )))
    };
    let interface = Interface {
        inputs: vec![number_input("x")?, number_input("y")?],
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("passes")?,
            LeafType::single(ValueType::Bool),
            ProducedEncoding::AtRuntime,
        ))],
    };
    let predicate = {
        let mut predicate = HirGraph::new();
        let x = predicate.add_node(HirParameterDyn::new(0, DataType::NUMBER));
        let passes = {
            let mut passes = HirCompareNumbers::new(Comparison::Greater);
            passes.x.connect(x)?;
            passes
                .y
                .connect(predicate.add_node(HirConstant::new(NumberValue(0.6))));
            predicate.add_node(passes)
        };
        predicate.add_output("passes", passes);
        predicate
    };
    let callee = Callee::new("x past 0.6", Some("x past 0.6".to_owned()), move |_| {
        let predicate: Box<dyn ErasedHirNode> = Box::new(predicate.clone());
        Box::pin(async move { Ok((predicate, Vec::new())) })
    });
    let rows_read = interface.rows_read(table)?;
    BoundFunction::new(Arc::new(interface), rows_read, callee)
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
