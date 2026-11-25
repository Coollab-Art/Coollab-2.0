//! A scene applied to every row of a Table (an implicit map,
//! `DtnForEachRow`): each row of an embedded CSV is a disc, at its
//! `position x` / `position y` (fractions of the image), read as one
//! position column, gray the brighter the later its row. The scene, called
//! once per row, takes the disc's `center` - found by the role the
//! `position` column plays, whatever its name - and its `weight`, found by
//! its name, and gives the center back with a radius in pixels, its weight
//! times a `scale` every row shares. Pairing the rows wrong, or giving every
//! row the same values, would size the discs wrong: from the sun to the
//! comet, 19, 9, 5 and 13 pixels.

use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::Callee;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use compiler::ir::UpdateRate;
use compiler::ir::*;
use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::prelude::NumberValue;
use slots::{
    Accepts, BoundTypes, Bundle, ElementRole, Encoding, FloatWidth, InputSlot, InputSlotContract,
    Interface, Member, OutputSlot, OutputSlotContract, Produces, Role, SimpleType, SlotId,
    SlotType, Table, TypeKind,
};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (rows, table) = rows(&mut graph)?;
    let discs = {
        let interface = disc_interface()?;
        let disc = DtnCall::new(
            "disc",
            &interface,
            &BoundTypes::default(),
            Callee::compiling("disc", disc()?),
            UpdateRate::EveryFrame,
        )?;
        let placement = interface.placement(|input| match input.as_str() {
            "scale" => Some(SlotType::single(TypeKind::Number)),
            _ => Some(table.clone()),
        })?;
        let mut discs = DtnForEachRow::new(disc, &placement.rows_read)?;
        discs.input_pin("center")?.connect(rows.clone())?;
        discs.input_pin("weight")?.connect(rows)?;
        let scale = graph.add_node(DtnConstant::new(NumberValue(12.0)));
        discs.input_pin("scale")?.connect(scale)?;
        graph.add_node(discs)
    };
    let render_size = graph.render_size();
    let drawn = {
        let mut pass = DtnAllInOneComputePass::new(DRAW_WGSL, TextureReads::NONE)?;
        pass.output_size()?.connect(render_size);
        one_invocation_per_pixel(&mut graph, &mut pass, render_size);
        bind_disc_columns(&mut graph, &mut pass, &discs)?;
        graph.add_node(pass)
    };
    graph.set_output(drawn.output_pin_named("image")?);
    Ok(Box::new(graph))
}

/// Binds the `center` and `radius` columns of `discs`, the Table a scene
/// applied per row gives, to `pass`'s `centers` and `radii`.
fn bind_disc_columns(
    graph: &mut DataGraph,
    pass: &mut DtnAllInOneComputePass,
    discs: &OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let Some(table) = discs.data_type().as_slot().and_then(SlotType::as_table) else {
        return Err(utils::internal_error!(
            "a scene applied per row gives a Table"
        ));
    };
    for (binding, column) in [("centers", "center"), ("radii", "radius")] {
        let mut member = DtnBundleMember::new(Bundle::clone(&table), &SlotId::new(column)?)?;
        member.bundle.connect(discs.clone())?;
        pass.input_pin(binding)?.connect(graph.add_node(member))?;
    }
    Ok(())
}

/// `CSV` parsed into a Table of a `position` column, playing the role of an
/// element's position, and a `weight` column, and the type of that Table.
fn rows(graph: &mut DataGraph) -> Result<(OutputPin<TypedAtConstruction>, SlotType)> {
    let table = Table::new(
        vec![
            Member {
                id: SlotId::new("position")?,
                slot_type: SlotType::column_of(TypeKind::Vector2),
                role: Some(Role::Element(ElementRole::Position)),
            },
            Member {
                id: SlotId::new("weight")?,
                slot_type: SlotType::column_of(TypeKind::Number),
                role: None,
            },
        ],
        vec![],
    )?;
    let mut parse = DtnParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table.slot_type()))
}

/// Takes a disc's `center`, an element's position, its `weight` and a
/// `scale`; gives the center back, and the radius `scale * weight`.
fn disc_interface() -> Result<Interface> {
    let input = |id: &str, kind, encoding| -> Result<InputSlotContract> {
        Ok(InputSlotContract::new(
            SlotId::new(id)?,
            SimpleType::single(kind),
            Accepts::List(vec![encoding]),
        ))
    };
    let output = |id: &str, kind| -> Result<OutputSlot> {
        Ok(OutputSlot::new(OutputSlotContract::new(
            SlotId::new(id)?,
            SimpleType::single(kind),
            Produces::AtRuntime,
        )))
    };
    let center = input(
        "center",
        TypeKind::Vector2,
        Encoding::Vector2(FloatWidth::F64),
    )?
    .with_role(Role::Element(ElementRole::Position));
    Ok(Interface {
        inputs: vec![
            InputSlot::new(center),
            InputSlot::new(input(
                "weight",
                TypeKind::Number,
                Encoding::Number(FloatWidth::F64),
            )?),
            InputSlot::new(input(
                "scale",
                TypeKind::Number,
                Encoding::Number(FloatWidth::F64),
            )?),
        ],
        outputs: vec![
            output("center", TypeKind::Vector2)?,
            output("radius", TypeKind::Number)?,
        ],
        functions: Vec::new(),
    })
}

/// What `disc_interface` declares, its parameters in its inputs' order.
fn disc() -> Result<DataGraph> {
    let mut disc = DataGraph::new();
    let center = disc.add_node(DtnParameterDyn::new(0, DataType::VECTOR2));
    let weight = disc.add_node(DtnParameterDyn::new(1, DataType::NUMBER));
    let scale = disc.add_node(DtnParameterDyn::new(2, DataType::NUMBER));
    let radius = {
        let mut radius = DtnMathExpression::new("{scale} * {weight}");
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
