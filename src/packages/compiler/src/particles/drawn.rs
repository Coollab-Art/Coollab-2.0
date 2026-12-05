//! The Table of the particles a filtered renderer draws: a system's particle Table compacted to the
//! particles passing the renderer's filter, so two renderers' filters may overlap (a particle drawn
//! as a sprite and as a glow), and a renderer stays a scene drawing a Table, knowing no index list
//! (`285-Particle Filters and Several Renderers.md`).

use super::bindings::{Access, Bindings, declare_and_connect_array, declare_elements};
use super::filter::{CONDITION, source_test};
use super::kernels::{SPREAD_INDEX_WGSL, SPREAD_INVOCATION_WGSL};
use super::shape::{shape_member, shape_member_contract, shape_member_of};
use super::{
    AttributeKey, Dimension, ParticleFilter, ParticleSystemPlan, attribute_wgsl_type, role_encoding,
};
use crate::gpu_helpers::{HirAllInOneComputePass, TextureReads};
use crate::hir_graph::HirGraph;
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::table::HirRowCount;
use crate::wgsl_composer::{CodeEnvironment, ComposedShader, WgslComposer};
use runtime::operations::prelude::WorkgroupsPastLimit;
use slots::prelude::IntegerValue;
use slots::{
    Bundle, BundleContract, Encoding, Form, LeafType, Member, OutputSlotContract, Produces, Role,
    SlotId, SlotType, Table,
};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// The id of the output of a system's Table of the particles the renderer of filter `index` draws.
pub(super) fn drawn_output_id(index: usize) -> SlotId {
    #[expect(
        clippy::unwrap_used,
        reason = "a word, a number and a word: a slot id whatever the number"
    )]
    SlotId::new(format!("drawn{index}_particles")).unwrap()
}

/// How a drawn Table tells each particle's source.
pub(super) enum DrawnSources {
    /// Its pool's hidden source column (`AttributeKey::Source`), compacted with its particle
    /// Table.
    Column(OutputPin<TypedAtConstruction>),
    /// Every particle passes the filter's sources: it names none, or a fixed population's.
    AllOfThem,
    /// No particle does: the filter names sources, none a fixed population's.
    NoneOfThem,
}

/// The columns a drawn Table holds, each by the attribute it holds, stored as the system stores it
/// in `dimension`: those of `table`'s columns playing a role, then the Table spawners' role-less
/// columns `plan` keeps (`ParticleSystemPlan::copied_columns`). A fixed population's other
/// columns are left out.
pub(super) fn drawn_columns(
    table: &Table,
    plan: &ParticleSystemPlan,
    dimension: Dimension,
) -> Vec<(AttributeKey, Encoding)> {
    let roles = (table.members().iter()).filter_map(|member| match member.role {
        Some(Role::Element(role)) if member.slot_type.column_type().is_some() => Some((
            AttributeKey::of_table_role(role),
            role_encoding(role, dimension),
        )),
        _ => None,
    });
    let columns = (plan.copied_columns().into_iter())
        .map(|(id, encoding)| (AttributeKey::Column(id), encoding));
    roles.chain(columns).collect()
}

/// The id of the column holding `key`, and the role it plays, if any.
fn column_of(key: &AttributeKey) -> Result<(SlotId, Option<Role>)> {
    match key {
        AttributeKey::Role(_) | AttributeKey::Derived(_) => {
            let role = (key.table_role())
                .with_internal_context(|| format!("a drawn Table holding {key:?}"))?;
            Ok((role.slot_id(), Some(Role::Element(role))))
        }
        AttributeKey::Column(id) => Ok((id.clone(), None)),
        AttributeKey::Custom(..) | AttributeKey::Source | AttributeKey::SizePart(_) => {
            Err(internal_error!("a drawn Table holding {key:?}"))
        }
    }
}

/// The type of a drawn Table: a column per attribute of `columns`, then the shape of the particles
/// drawn, which a particle Table carries.
pub(super) fn drawn_table(columns: &[(AttributeKey, Encoding)]) -> Result<Table> {
    let members = (columns.iter())
        .map(|(key, encoding)| {
            let (id, role) = column_of(key)?;
            Ok(Member {
                id,
                slot_type: SlotType::column_holding(encoding),
                role,
            })
        })
        .collect::<Result<_>>()?;
    Table::new(members, vec![shape_member()?]).internal_context("a drawn particle Table")
}

/// The output slot of the drawn Table `id`, of `columns` (`drawn_table`).
pub(super) fn drawn_contract(
    id: SlotId,
    columns: &[(AttributeKey, Encoding)],
) -> Result<OutputSlotContract> {
    let members = (columns.iter())
        .map(|(key, encoding)| {
            let (id, role) = column_of(key)?;
            let contract = OutputSlotContract::column(
                id,
                LeafType::holding(encoding, Form::List),
                Produces::Fixed(*encoding),
            );
            Ok(match role {
                Some(role) => contract.with_role(role),
                None => contract,
            })
        })
        .chain([shape_member_contract()])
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
    graph: &mut HirGraph,
    table: &Table,
    plan: &ParticleSystemPlan,
    particles: OutputPin<TypedAtConstruction>,
    sources: DrawnSources,
    filter: &ParticleFilter,
    dimension: Dimension,
) -> Result<OutputPin<TypedAtConstruction>> {
    let columns = drawn_columns(table, plan, dimension);
    let kernel = drawn_kernel(&columns, plan, &sources, filter, dimension)?;
    let rows = {
        let mut count = HirRowCount::new(table.clone())?;
        count.table.connect(particles.clone())?;
        graph.add_node(count)
    };
    let drawn = {
        let mut pass = HirAllInOneComputePass::new(&kernel.wgsl, TextureReads::NONE)
            .with_internal_context(|| format!("the drawn particles' kernel:\n{}", kernel.wgsl))?;
        pass.label = Some("drawn particles".to_owned());
        pass.workgroups_past_limit = WorkgroupsPastLimit::SpreadOverY;
        // The dispatch covers the capacity; the kernel stops at the count, known only on the GPU
        // for a pool's Table.
        pass.invocation_count_x.connect(rows);
        pass.input_pin(kernel.binding(ROW_COUNT)?)?.connect(rows)?;
        pass.input_pin(kernel.binding(DRAWN_COUNT)?)?
            .connect(graph.add_node(HirConstant::new(IntegerValue(0))))?;
        if let DrawnSources::Column(column) = sources {
            pass.input_pin(kernel.binding(SOURCES)?)?.connect(column)?;
        }
        for (key, encoding) in &columns {
            let (id, _) = column_of(key)?;
            let member = {
                let mut member = HirBundleMember::new(Bundle::clone(table), &id)?;
                member.bundle.connect(particles.clone())?;
                graph.add_node(member)
            };
            let particles_column = kernel.binding(&particles_binding(&id))?;
            let drawn_column = kernel.binding(&drawn_binding(&id))?;
            declare_elements(&mut pass, [(drawn_column, *encoding)])?;
            declare_and_connect_array(&mut pass, particles_column, *encoding, member)?;
            // Written up to the count it counts.
            let zeroed = {
                let zeroed = HirZeroedBuffer::new(*encoding, BufferLengthSlot::count(rows))?;
                graph.add_node(zeroed)
            };
            pass.input_pin(drawn_column)?.connect(zeroed)?;
            pass.buffer_counted_by(drawn_column, kernel.binding(DRAWN_COUNT)?)?;
        }
        graph.add_node(pass)
    };
    let bundle = {
        let drawn_table = drawn_table(&columns)?;
        let mut bundle = HirBundle::new(Bundle::clone(&drawn_table));
        for (key, _) in &columns {
            let (id, _) = column_of(key)?;
            bundle
                .input_pin(id.as_str())?
                .connect(drawn.output_pin_named(kernel.binding(&drawn_binding(&id))?)?)?;
        }
        // The particle Table's shape, which every Table drawn of it carries.
        let shape = shape_member_of(table).internal_context("a particle Table with no shape")?;
        let mut shape_member = HirBundleMember::new(Bundle::clone(table), &shape.id)?;
        shape_member.bundle.connect(particles)?;
        bundle
            .input_pin(shape.id.as_str())?
            .connect(graph.add_node(shape_member))?;
        graph.add_node(bundle)
    };
    Ok(bundle.into_output_pin())
}

const ROW_COUNT: &str = "row_count";
const DRAWN_COUNT: &str = "drawn_count";
const SOURCES: &str = "sources";

/// The binding of the particle Table's column `id`.
fn particles_binding(id: &SlotId) -> String {
    format!("particles_{id}")
}

/// The binding of the drawn Table's column `id`.
fn drawn_binding(id: &SlotId) -> String {
    format!("drawn_{id}")
}

/// The compaction kernel: each particle's filter tested - a role its condition reads the Table
/// lacks folded to its default, as everywhere - and a particle passing copied at the next row of
/// the drawn Table.
fn drawn_kernel(
    columns: &[(AttributeKey, Encoding)],
    plan: &ParticleSystemPlan,
    sources: &DrawnSources,
    filter: &ParticleFilter,
    dimension: Dimension,
) -> Result<ComposedShader> {
    let mut bindings = Bindings::new();
    bindings.storage(Access::Read, ROW_COUNT, "u32");
    bindings.storage(Access::ReadWrite, DRAWN_COUNT, "atomic<u32>");
    if let DrawnSources::Column(_) = sources {
        bindings.array(Access::Read, SOURCES, "u32");
    }
    for (key, encoding) in columns {
        let (id, _) = column_of(key)?;
        let wgsl_type = attribute_wgsl_type(*encoding)?;
        bindings.array(Access::Read, &particles_binding(&id), wgsl_type);
        bindings.array(Access::ReadWrite, &drawn_binding(&id), wgsl_type);
    }
    let mut composer = WgslComposer::new(bindings.wgsl())?;
    let copied_columns = plan.copied_columns();
    let condition = match filter.condition_wgsl(&copied_columns, dimension)? {
        Some(condition) => {
            Some(composer.add_part(&condition, &[], &CodeEnvironment::of_dimension(dimension))?)
        }
        None => None,
    };
    composer.finish(|written| {
        let mut tests = Vec::new();
        match sources {
            DrawnSources::Column(_) => {
                if !filter.sources.is_empty() {
                    let column = format!("{}[index]", written.prelude_item(SOURCES)?);
                    tests.push(source_test(&column, &filter.sources));
                }
            }
            DrawnSources::AllOfThem => {}
            DrawnSources::NoneOfThem => tests.push("false".to_owned()),
        }
        if let Some(condition) = &condition {
            let arguments = (filter.condition_reads(&copied_columns, dimension)?.iter())
                .map(|(key, _)| {
                    let stored = columns.iter().any(|(stored, _)| stored == key);
                    match (stored, key) {
                        (true, _) => {
                            let (id, _) = column_of(key)?;
                            Ok(format!(
                                "{}[index]",
                                written.prelude_item(&particles_binding(&id))?
                            ))
                        }
                        (false, AttributeKey::Role(_) | AttributeKey::Derived(_)) => {
                            key.default_wgsl(dimension)
                        }
                        (
                            false,
                            AttributeKey::Column(_)
                            | AttributeKey::Custom(..)
                            | AttributeKey::Source
                            | AttributeKey::SizePart(_),
                        ) => Err(internal_error!(
                            "a drawn Table's condition reads {key:?}, which its Table lacks"
                        )),
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            tests.push(format!(
                "{}({})",
                written.part_item(condition, CONDITION)?,
                arguments.join(", ")
            ));
        }
        let test = if tests.is_empty() {
            String::new()
        } else {
            format!("    if !({}) {{ return; }}\n", tests.join(" && "))
        };
        let mut copies = String::new();
        for (key, _) in columns {
            let (id, _) = column_of(key)?;
            copies += &format!(
                "    {}[row] = {}[index];\n",
                written.prelude_item(&drawn_binding(&id))?,
                written.prelude_item(&particles_binding(&id))?
            );
        }
        let (row_count, drawn_count) = (
            written.prelude_item(ROW_COUNT)?,
            written.prelude_item(DRAWN_COUNT)?,
        );
        Ok(format!(
            r"@compute @workgroup_size(64)
fn main({SPREAD_INVOCATION_WGSL}) {{
    let index = {SPREAD_INDEX_WGSL};
    if index >= {row_count} {{ return; }}
{test}    let row = atomicAdd(&{drawn_count}, 1u);
{copies}}}
"
        ))
    })
}
