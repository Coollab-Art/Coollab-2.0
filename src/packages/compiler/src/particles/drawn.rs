//! The Table of the particles a filtered renderer draws: a system's particle Table compacted to the
//! particles passing the renderer's filter, so two renderers' filters may overlap (a particle drawn
//! as a sprite and as a glow).

use super::{Dimension, ParticleFilter, attribute_wgsl_type, role_default_wgsl, role_encoding};
use crate::data_graph::{DataGraph, DataNode};
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::table::DtnRowCount;
use slots::prelude::IntegerValue;
use slots::{
    Bundle, ElementRole, Encoding, Member, OutputSlotContract, Produces, Role, SlotId, SlotType,
    Table,
};
use utils::{OptionExt, Result, ResultExt};

/// The id of the output of a system's Table of the particles the renderer of filter `index` draws.
pub(super) fn drawn_output_id(index: usize) -> Result<SlotId> {
    SlotId::new(format!("drawn{index}_particles"))
}

/// How a drawn Table tells each particle's source: its pool's hidden source column, compacted with
/// its particle Table, or a fixed population's one source.
pub(super) enum DrawnSources {
    /// The column of each row's index among the plan's births, and the indices passing the filter.
    Column {
        column: OutputPin<TypedAtConstruction>,
        passing: Vec<usize>,
    },
    /// Whether the population's particles, all of one source, pass the filter's sources.
    Folded(bool),
}

/// The roles a drawn Table holds: those of `table`'s columns playing one, each stored as `table`
/// plays it in `dimension`. A renderer reads roles alone; the other columns are left out.
pub(super) fn drawn_roles(table: &Table, dimension: Dimension) -> Vec<(ElementRole, Encoding)> {
    (table.members().iter())
        .filter_map(|member| match member.role {
            Some(Role::Element(role)) if member.slot_type.column_type().is_some() => {
                Some((role, role_encoding(role, dimension)))
            }
            _ => None,
        })
        .collect()
}

/// The type of a drawn Table: a column per role of `roles`.
pub(super) fn drawn_table(roles: &[(ElementRole, Encoding)]) -> Result<Table> {
    let columns = (roles.iter())
        .map(|(role, encoding)| Member {
            id: role.slot_id(),
            slot_type: SlotType::column_of(encoding.kind()),
            role: Some(Role::Element(*role)),
        })
        .collect();
    Table::new(columns, Vec::new()).internal_context("a drawn particle Table")
}

/// The output slot of the drawn Table `id`, of `roles`.
pub(super) fn drawn_contract(
    id: SlotId,
    roles: &[(ElementRole, Encoding)],
) -> Result<OutputSlotContract> {
    let table = drawn_table(roles)?;
    let members = (roles.iter())
        .map(|(role, encoding)| {
            let member = (table.column_with_role(*role))
                .internal_context("a drawn Table's role without its column")?;
            let slot_type = (member.slot_type.as_simple())
                .internal_context("a drawn Table's column is no simple type")?;
            Ok(OutputSlotContract::column(
                member.id.clone(),
                slot_type.clone(),
                Produces::Fixed(*encoding),
            )
            .with_role(Role::Element(*role)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(OutputSlotContract::bundle(
        id,
        slots::BundleContract::new(members, true)?,
    ))
}

/// The particles of the particle Table `particles`, of type `table`, passing `filter`, their sources
/// told by `sources`, into a Table of [`drawn_roles`]: one invocation per particle, those passing
/// appended, counted on the GPU.
pub(super) fn drawn_particles(
    graph: &mut DataGraph,
    table: &Table,
    particles: OutputPin<TypedAtConstruction>,
    sources: DrawnSources,
    filter: &ParticleFilter,
    dimension: Dimension,
) -> Result<OutputPin<TypedAtConstruction>> {
    let roles = drawn_roles(table, dimension);
    let wgsl = drawn_wgsl(&roles, &sources, filter, dimension)?;
    let rows = {
        let mut count = DtnRowCount::new(table.clone())?;
        count.table.connect(particles.clone())?;
        graph.add_node(count)
    };
    let drawn = {
        let mut pass = DtnAllInOneComputePass::new(&wgsl, TextureReads::NONE)
            .with_internal_context(|| format!("the drawn particles' kernel:\n{wgsl}"))?;
        pass.label = Some("drawn particles".to_owned());
        // The dispatch covers the capacity; the kernel stops at the count, known only on the GPU
        // for a pool's Table.
        pass.invocation_count_x.connect(rows);
        pass.input_pin(ROW_COUNT)?.connect(rows)?;
        pass.input_pin(DRAWN_COUNT)?
            .connect(graph.add_node(DtnConstant::new(IntegerValue(0))))?;
        if let DrawnSources::Column { column, .. } = sources {
            pass.input_pin(SOURCES)?.connect(column)?;
        }
        for (role, encoding) in &roles {
            let column = (table.column_with_role(*role))
                .internal_context("a drawn role without its column")?;
            let member = {
                let mut member = DtnBundleMember::new(Bundle::clone(table), &column.id)?;
                member.bundle.connect(particles.clone())?;
                graph.add_node(member)
            };
            pass.input_pin(&in_binding(*role))?.connect(member)?;
            // Written up to the count it counts.
            let mut zeroed = DtnZeroedBuffer::new(*encoding)?;
            zeroed.length.connect(rows);
            pass.input_pin(&out_binding(*role))?
                .connect(graph.add_node(zeroed))?;
            pass.buffer_counted_by(&out_binding(*role), DRAWN_COUNT)?;
        }
        graph.add_node(pass)
    };
    let drawn_table = drawn_table(&roles)?;
    let mut bundle = DtnBundle::new(Bundle::clone(&drawn_table));
    for (role, _) in &roles {
        bundle
            .input_pin(role.slot_id().as_str())?
            .connect(drawn.output_pin_named(&out_binding(*role))?)?;
    }
    Ok(graph.add_node(bundle).into_output_pin())
}

const ROW_COUNT: &str = "row_count";
const DRAWN_COUNT: &str = "drawn_count";
const SOURCES: &str = "sources";

fn in_binding(role: ElementRole) -> String {
    format!("in_{}", role.slot_id())
}

fn out_binding(role: ElementRole) -> String {
    format!("out_{}", role.slot_id())
}

/// The compaction kernel: each particle's roles its condition reads loaded - a role the Table
/// lacks folded to its default, as everywhere - its filter tested, and a particle passing copied
/// at the next row of the drawn Table.
fn drawn_wgsl(
    roles: &[(ElementRole, Encoding)],
    sources: &DrawnSources,
    filter: &ParticleFilter,
    dimension: Dimension,
) -> Result<String> {
    let mut wgsl = dimension.aliases_wgsl().to_owned();
    wgsl += &format!(
        "@group(0) @binding(0) var<storage, read> {ROW_COUNT}: u32;\n@group(0) @binding(1) var<storage, read_write> {DRAWN_COUNT}: atomic<u32>;\n"
    );
    let mut next_binding = 2;
    let mut binding = || {
        next_binding += 1;
        next_binding - 1
    };
    let mut tests = Vec::new();
    match sources {
        DrawnSources::Column { passing, .. } => {
            wgsl += &format!(
                "@group(0) @binding({}) var<storage, read> {SOURCES}: array<u32>;\n",
                binding()
            );
            if !filter.sources.is_empty() {
                let of_source: Vec<String> = (passing.iter())
                    .map(|index| format!("{SOURCES}[index] == {index}u"))
                    .collect();
                tests.push(match of_source.is_empty() {
                    true => "false".to_owned(),
                    false => format!("({})", of_source.join(" || ")),
                });
            }
        }
        DrawnSources::Folded(passes) => {
            if !passes {
                tests.push("false".to_owned());
            }
        }
    }
    let mut copies = String::new();
    for (role, encoding) in roles {
        let ty = attribute_wgsl_type(*encoding)?;
        let (input, output) = (in_binding(*role), out_binding(*role));
        wgsl += &format!(
            "@group(0) @binding({}) var<storage, read> {input}: array<{ty}>;\n@group(0) @binding({}) var<storage, read_write> {output}: array<{ty}>;\n",
            binding(),
            binding()
        );
        copies += &format!("    {output}[row] = {input}[index];\n");
    }
    let mut loads = String::new();
    if let Some(condition) = filter.condition_wgsl(dimension)? {
        wgsl += &condition;
        let read = filter.condition_roles();
        for role in &read {
            let value = match roles.iter().any(|(stored, _)| stored == role) {
                true => format!("{}[index]", in_binding(*role)),
                false => role_default_wgsl(*role, dimension)?,
            };
            loads += &format!("    let {} = {value};\n", role.slot_id());
        }
        let arguments: Vec<String> = read.iter().map(|role| role.slot_id().to_string()).collect();
        tests.push(format!("condition({})", arguments.join(", ")));
    }
    let test = match tests.is_empty() {
        true => String::new(),
        false => format!("    if !({}) {{ return; }}\n", tests.join(" && ")),
    };
    Ok(format!(
        r"{wgsl}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= {ROW_COUNT} {{ return; }}
{loads}{test}    let row = atomicAdd(&{DRAWN_COUNT}, 1u);
{copies}}}
"
    ))
}
