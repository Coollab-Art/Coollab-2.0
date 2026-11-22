//! The Table of the particles a filtered renderer draws: a system's particle Table compacted to the
//! particles passing the renderer's filter, so two renderers' filters may overlap (a particle drawn
//! as a sprite and as a glow).

use super::{
    AttributeKey, Dimension, ParticleFilter, ParticleSystemPlan, attribute_wgsl_type,
    role_default_wgsl, role_encoding,
};
use crate::data_graph::{DataGraph, DataNode};
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::table::DtnRowCount;
use slots::prelude::IntegerValue;
use slots::{
    Bundle, BundleContract, Encoding, Member, OutputSlotContract, Produces, Role, Shape,
    SimpleType, SlotId, SlotType, Table,
};
use utils::{Result, ResultExt, internal_error};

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

/// The columns a drawn Table holds, each by the attribute it holds, stored as the system stores it
/// in `dimension`: those of `table`'s columns playing a role, then the Table spawners' role-less
/// columns `plan` keeps (`ParticleSystemPlan::columns`). A fixed population's other columns are
/// left out.
pub(super) fn drawn_columns(
    table: &Table,
    plan: &ParticleSystemPlan,
    dimension: Dimension,
) -> Vec<(AttributeKey, Encoding)> {
    let roles = (table.members().iter()).filter_map(|member| match member.role {
        Some(Role::Element(role)) if member.slot_type.column_type().is_some() => {
            Some((AttributeKey::Role(role), role_encoding(role, dimension)))
        }
        _ => None,
    });
    let columns =
        (plan.columns().into_iter()).map(|(id, encoding)| (AttributeKey::Column(id), encoding));
    roles.chain(columns).collect()
}

/// The id of the column holding `key`, and the role it plays, if any.
fn column_of(key: &AttributeKey) -> Result<(SlotId, Option<Role>)> {
    match key {
        AttributeKey::Role(role) => Ok((role.slot_id(), Some(Role::Element(*role)))),
        AttributeKey::Column(id) => Ok((id.clone(), None)),
        AttributeKey::Custom(..) | AttributeKey::Spawner => {
            Err(internal_error!("a drawn Table holding {key:?}"))
        }
    }
}

/// The type of a drawn Table: a column per attribute of `columns`.
pub(super) fn drawn_table(columns: &[(AttributeKey, Encoding)]) -> Result<Table> {
    let members = (columns.iter())
        .map(|(key, encoding)| {
            let (id, role) = column_of(key)?;
            Ok(Member {
                id,
                slot_type: SlotType::column_of(encoding.kind()),
                role,
            })
        })
        .collect::<Result<_>>()?;
    Table::new(members, Vec::new()).internal_context("a drawn particle Table")
}

/// The output slot of the drawn Table `id`, of `columns`.
pub(super) fn drawn_contract(
    id: SlotId,
    columns: &[(AttributeKey, Encoding)],
) -> Result<OutputSlotContract> {
    let members = (columns.iter())
        .map(|(key, encoding)| {
            let (id, role) = column_of(key)?;
            let contract = OutputSlotContract::column(
                id,
                SimpleType::shaped(encoding.kind(), Shape::Buffer),
                Produces::Fixed(*encoding),
            );
            Ok(match role {
                Some(role) => contract.with_role(role),
                None => contract,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(OutputSlotContract::bundle(
        id,
        BundleContract::new(members, true)?,
    ))
}

/// The particles of the particle Table `particles`, of type `table`, passing `filter`, their sources
/// told by `sources`, into a Table of [`drawn_columns`]: one invocation per particle, those passing
/// appended, counted on the GPU.
pub(super) fn drawn_particles(
    graph: &mut DataGraph,
    table: &Table,
    plan: &ParticleSystemPlan,
    particles: OutputPin<TypedAtConstruction>,
    sources: DrawnSources,
    filter: &ParticleFilter,
    dimension: Dimension,
) -> Result<OutputPin<TypedAtConstruction>> {
    let columns = drawn_columns(table, plan, dimension);
    let wgsl = drawn_wgsl(&columns, plan, &sources, filter, dimension)?;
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
        for (index, (key, encoding)) in columns.iter().enumerate() {
            let (id, _) = column_of(key)?;
            let member = {
                let mut member = DtnBundleMember::new(Bundle::clone(table), &id)?;
                member.bundle.connect(particles.clone())?;
                graph.add_node(member)
            };
            pass.input_pin(&in_binding(index))?.connect(member)?;
            // Written up to the count it counts.
            let mut zeroed = DtnZeroedBuffer::new(*encoding)?;
            zeroed.length.connect(rows);
            pass.input_pin(&out_binding(index))?
                .connect(graph.add_node(zeroed))?;
            pass.buffer_counted_by(&out_binding(index), DRAWN_COUNT)?;
        }
        graph.add_node(pass)
    };
    let drawn_table = drawn_table(&columns)?;
    let mut bundle = DtnBundle::new(Bundle::clone(&drawn_table));
    for (index, (key, _)) in columns.iter().enumerate() {
        let (id, _) = column_of(key)?;
        bundle
            .input_pin(id.as_str())?
            .connect(drawn.output_pin_named(&out_binding(index))?)?;
    }
    Ok(graph.add_node(bundle).into_output_pin())
}

const ROW_COUNT: &str = "row_count";
const DRAWN_COUNT: &str = "drawn_count";
const SOURCES: &str = "sources";

/// By the column's index, never its name: a column's could end in a digit, which the WGSL writer
/// would rename.
fn in_binding(index: usize) -> String {
    format!("in{index}_column")
}

fn out_binding(index: usize) -> String {
    format!("out{index}_column")
}

/// The compaction kernel: each particle's attributes its condition reads loaded - a role the
/// Table lacks folded to its default, as everywhere - its filter tested, and a particle passing
/// copied at the next row of the drawn Table.
fn drawn_wgsl(
    columns: &[(AttributeKey, Encoding)],
    plan: &ParticleSystemPlan,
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
    for (index, (_, encoding)) in columns.iter().enumerate() {
        let ty = attribute_wgsl_type(*encoding)?;
        let (input, output) = (in_binding(index), out_binding(index));
        wgsl += &format!(
            "@group(0) @binding({}) var<storage, read> {input}: array<{ty}>;\n@group(0) @binding({}) var<storage, read_write> {output}: array<{ty}>;\n",
            binding(),
            binding()
        );
        copies += &format!("    {output}[row] = {input}[index];\n");
    }
    let mut loads = String::new();
    let plan_columns = plan.columns();
    if let Some(condition) = filter.condition_wgsl(&plan_columns, dimension)? {
        wgsl += &condition;
        let mut arguments = Vec::new();
        // Named by their place, never as the condition names them: a column may be named like
        // one of the kernel's own variables.
        for (argument, (key, encoding)) in
            (filter.condition_reads(&plan_columns, dimension).iter()).enumerate()
        {
            let stored = columns.iter().position(|(stored, _)| stored == key);
            let value = match (stored, key) {
                (Some(index), _) => format!("{}[index]", in_binding(index)),
                (None, AttributeKey::Role(role)) => role_default_wgsl(*role, dimension)?,
                (
                    None,
                    AttributeKey::Column(_) | AttributeKey::Custom(..) | AttributeKey::Spawner,
                ) => {
                    format!("{}()", attribute_wgsl_type(*encoding)?)
                }
            };
            loads += &format!("    let read{argument}_value = {value};\n");
            arguments.push(format!("read{argument}_value"));
        }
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
