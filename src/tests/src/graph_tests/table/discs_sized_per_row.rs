//! A scene called on each row of a Table (`HirForEachRow`, as a Filter calls its
//! predicate): each row of an embedded CSV is a disc, at its
//! `position x` / `position y` (fractions of the image), read as one
//! position column, gray the brighter the later its row. The scene, called
//! once per row, takes the disc's `center` - found by the role the
//! `position` column plays, whatever its name - and its `weight`, the one
//! unroled number column, and gives the center back with a radius in pixels, its weight
//! times a `scale` every row shares. Pairing the rows wrong, or giving every
//! row the same values, would size the discs wrong: from the sun to the
//! comet, 19, 9, 5 and 13 pixels.

use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::Callee;
use compiler::gpu_helpers::{HirAllInOneComputePass, TextureReads};
use compiler::hir_graph::*;
use compiler::ir::UpdateRate;
use compiler::ir::*;
use compiler::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::prelude::NumberValue;
use slots::{
    AcceptedEncodings, BoundTypes, Bundle, ElementRole, Encoding, InputSlot, InputSlotContract,
    Interface, LeafType, Member, OutputSlot, OutputSlotContract, ProducedEncoding, Role, SlotId,
    SlotType, Table, ValueType,
};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (rows, table) = rows(&mut graph)?;
    let discs = {
        let interface = disc_interface()?;
        let disc = HirCall::new(
            "disc",
            &interface,
            &BoundTypes::default(),
            Callee::compiling("disc", disc()?),
            UpdateRate::EveryFrame,
        )?;
        // Every row shares `scale`: only the other inputs read the rows.
        let reading_rows = Interface {
            inputs: (interface.inputs.iter())
                .filter(|input| input.contract.id.as_str() != "scale")
                .cloned()
                .collect(),
            outputs: Vec::new(),
        };
        let rows_read = reading_rows.rows_read(&table)?;
        let mut discs = HirForEachRow::new(disc, &table, &rows_read)?;
        discs.input_pin("center")?.connect(rows.clone())?;
        discs.input_pin("weight")?.connect(rows)?;
        let scale = graph.add_node(HirConstant::new(NumberValue(12.0)));
        discs.input_pin("scale")?.connect(scale)?;
        graph.add_node(discs)
    };
    let render_size = graph.render_size();
    let drawn = {
        let mut pass = HirAllInOneComputePass::new(
            DRAW_WGSL,
            TextureReads::NONE,
            &[("image", Encoding::SRGB_STRAIGHT_IN_RANGE)],
        )?;
        pass.output_size()?.connect(render_size);
        one_invocation_per_pixel(&mut graph, &mut pass, render_size);
        bind_disc_columns(&mut graph, &mut pass, &discs)?;
        graph.add_node(pass)
    };
    graph.set_output(drawn.output_pin_named("image")?);
    Ok(Box::new(graph))
}

/// Binds the `center` and `radius` columns of `discs`, the Table a scene
/// called on each row gives, to `pass`'s `centers` and `radii`.
fn bind_disc_columns(
    graph: &mut HirGraph,
    pass: &mut HirAllInOneComputePass,
    discs: &OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let Some(table) = discs.pin_type().as_data_slot().and_then(SlotType::as_table) else {
        return Err(utils::internal_error!(
            "a scene called on each row gives a Table"
        ));
    };
    for (binding, column) in [("centers", "center"), ("radii", "radius")] {
        let mut member = HirBundleMember::new(Bundle::clone(&table), &SlotId::new(column)?)?;
        member.bundle.connect(discs.clone())?;
        pass.input_pin(binding)?.connect(graph.add_node(member))?;
    }
    Ok(())
}

/// `CSV` parsed into a Table of a `position` column, playing the role of an
/// element's position, and a `weight` column, and that Table.
fn rows(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let table = Table::new(
        vec![
            Member::deducing_role(
                SlotId::new("position")?,
                SlotType::column_of(ValueType::Vector2),
            ),
            Member {
                id: SlotId::new("weight")?,
                slot_type: SlotType::column_of(ValueType::Number),
                role: None,
            },
        ],
        vec![],
    )?;
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

/// Takes a disc's `center`, an element's position, its `weight` and a
/// `scale`; gives the center back, and the radius `scale * weight`.
fn disc_interface() -> Result<Interface> {
    let input = |id: &str, value_type, encoding| -> Result<InputSlotContract> {
        Ok(InputSlotContract::new(
            SlotId::new(id)?,
            LeafType::single(value_type),
            AcceptedEncodings::List(vec![encoding]),
        ))
    };
    let output = |id: &str, value_type| -> Result<OutputSlot> {
        Ok(OutputSlot::new(OutputSlotContract::new(
            SlotId::new(id)?,
            LeafType::single(value_type),
            ProducedEncoding::AtRuntime,
        )))
    };
    let center = input("center", ValueType::Vector2, Encoding::Vector2)?
        .with_role(Role::Element(ElementRole::Position));
    Ok(Interface {
        inputs: vec![
            InputSlot::new(center),
            InputSlot::new(input("weight", ValueType::Number, Encoding::Number)?),
            InputSlot::new(input("scale", ValueType::Number, Encoding::Number)?),
        ],
        outputs: vec![
            output("center", ValueType::Vector2)?,
            output("radius", ValueType::Number)?,
        ],
    })
}

/// What `disc_interface` declares, its parameters in its inputs' order.
fn disc() -> Result<HirGraph> {
    let mut disc = HirGraph::new();
    let center = disc.add_node(HirParameterDyn::new(0, DataType::VECTOR2));
    let weight = disc.add_node(HirParameterDyn::new(1, DataType::NUMBER));
    let scale = disc.add_node(HirParameterDyn::new(2, DataType::NUMBER));
    let radius = {
        let mut radius = HirMathExpression::new("{scale} * {weight}");
        radius.input_pin("scale")?.connect(scale)?;
        radius.input_pin("weight")?.connect(weight)?;
        disc.add_node(radius)
    };
    disc.add_output("center", center);
    disc.add_output("radius", radius);
    Ok(disc)
}

const CSV: &str = r"position x,position y,weight
0.25,0.3,1.6
0.7,0.25,0.75
0.5,0.7,0.4
0.85,0.75,1.1
";

const DRAW_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> centers: array<vec2f>;
@group(0) @binding(1) var<storage, read> radii: array<f32>;
@group(0) @binding(2) var image: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let pixel = vec2f(id.xy) + 0.5;
    let count = arrayLength(&centers);
    var gray = 0.0;
    for (var row = 0u; row < count; row++) {
        let center = centers[row] * vec2f(size);
        if distance(pixel, center) < radii[row] {
            gray = f32(row + 1u) / f32(count);
        }
    }
    textureStore(image, id.xy, vec4f(gray, gray, gray, 1.0));
}
";
