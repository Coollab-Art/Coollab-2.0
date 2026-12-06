//! The callee of a fixed population's system: its attributes seeded by their kernels from its
//! population's columns, stepped, and gathered into its particle Table.

use super::drawn::{DrawnSources, drawn_output_id, drawn_particles};
use super::grid::Alive;
use super::kernels::{
    BoundInput, Kernel, PLACEMENT, ROW_COUNT, population_birth, population_columns, seed_kernel,
    update_kernels,
};
use super::shape::{is_shape_member, shape_member, shape_member_contract};
use super::step::{
    AttributeBuffers, RuleArgument, add_update, attribute_buffer, buffer_state,
    connect_random_seeds, parameter, parameters_by_slot, rule_argument, rule_arguments_from,
    seconds, takes_field,
};
use super::system_sources::NotCopied;
use super::{
    AttributeKey, Composition, Dimension, ParticleFilter, ParticleSystemPlan, Storage,
    SystemSource, Writer, attribute_domain, attribute_stored,
};
use crate::hir_graph::HirGraph;
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::table::HirRowCount;
use runtime::operations::prelude::*;
use slots::{
    BoundTypes, Bundle, BundleContract, ClockRole, ElementRole, Encoding, InheritedRole, Interface,
    Member, OutputSlotContract, ProducedEncoding, Role, SlotId, SlotType, Table,
};
use utils::{OptionExt, Result, ResultExt};

/// Where a fixed population's kept attribute's column comes from.
#[derive(Clone, Debug)]
pub(super) enum AttributeColumn {
    /// The population's column of this id, as it is: written at birth by the population alone.
    Population(SlotId),
    /// Written at birth only, by its seeding kernel, which runs again only when its arguments
    /// change: a pure op, cached.
    Seeded,
    /// Updated: a buffer state, seeded by its own kernel, named by its attribute
    /// (`AttributeKey::state_id`), so a recompile adding an attribute keeps the others.
    State(StateId),
}

/// Every attribute the system stores, and where its column comes from.
pub(super) fn attribute_columns(
    plan: &ParticleSystemPlan,
    seeded: &[(AttributeKey, SlotId)],
) -> Result<Vec<(super::Attribute, AttributeColumn)>> {
    let birth = population_birth(plan)?;
    let mut columns = Vec::new();
    for attribute in &plan.attributes {
        if attribute.storage == Storage::Folded {
            continue;
        }
        let as_it_is = match birth.compositions.get(&attribute.key) {
            Some(Composition {
                set: Some(Writer::Column(_)),
                multiply,
                add,
            }) if attribute.storage == Storage::ReadOnly
                && multiply.is_empty()
                && add.is_empty() =>
            {
                seeded.iter().find(|(key, _)| *key == attribute.key)
            }
            _ => None,
        };
        let column = match (as_it_is, attribute.storage) {
            (Some((_, id)), _) => AttributeColumn::Population(id.clone()),
            (None, Storage::ReadWrite) => {
                AttributeColumn::State(attribute.key.state_id("attribute"))
            }
            (None, Storage::ReadOnly | Storage::Folded) => AttributeColumn::Seeded,
        };
        columns.push((attribute.clone(), column));
    }
    Ok(columns)
}

/// The particle Table: a column per stored attribute playing a role, in the roles' order, then
/// the population's other members - but its role-less columns named like a role, which a role's
/// column would share a name with, returned left out, as a Table spawner's are.
pub(super) fn output_table(
    population: &Table,
    seeded: &[(AttributeKey, SlotId)],
    plan: &ParticleSystemPlan,
    attributes: &[(super::Attribute, AttributeColumn)],
    dimension: Dimension,
) -> Result<(Table, Vec<(SlotId, NotCopied)>)> {
    let mut columns = Vec::new();
    // TODO(Particles) a public custom attribute's column, `<instance label>.<id>`, once a slot id
    // can carry it.
    for (role, holding) in plan.table_columns() {
        let member = match column_of(attributes, &holding.key)? {
            AttributeColumn::Population(id) => population_member(population, id)?.clone(),
            AttributeColumn::Seeded | AttributeColumn::State(_) => Member::playing(
                role,
                SlotType::column_holding(&super::role_encoding(role, dimension)),
            ),
        };
        columns.push(member);
    }
    // Its system's shape, never the one a population's Table carries.
    let forwarded = (population.members().iter()).filter(|member| {
        !seeded.iter().any(|(_, id)| *id == member.id) && !is_shape_member(member)
    });
    let (forwarded_columns, table_wide): (Vec<&Member>, Vec<&Member>) =
        forwarded.partition(|member| member.slot_type.column_type().is_some());
    let (named_like_a_role, forwarded_columns): (Vec<&Member>, Vec<&Member>) = (forwarded_columns
        .into_iter())
    .partition(|member| ElementRole::from_name(member.id.as_str()).is_some());
    columns.extend(forwarded_columns.into_iter().cloned());
    let table_wide = (table_wide.into_iter().cloned())
        .chain([shape_member()?])
        .collect();
    let left_out = (named_like_a_role.into_iter())
        .map(|member| (member.id.clone(), NotCopied::NamedLikeARole))
        .collect();
    let table = Table::new(columns, table_wide).internal_context("the particle Table")?;
    Ok((table, left_out))
}

/// Where the column of the stored attribute `key` comes from.
fn column_of<'a>(
    attributes: &'a [(super::Attribute, AttributeColumn)],
    key: &AttributeKey,
) -> Result<&'a AttributeColumn> {
    (attributes.iter())
        .find(|(attribute, _)| attribute.key == *key)
        .map(|(_, column)| column)
        .with_internal_context(|| format!("{key:?} is not stored"))
}

fn population_member<'a>(population: &'a Table, id: &SlotId) -> Result<&'a Member> {
    (population.members().iter())
        .find(|member| member.id == *id)
        .with_internal_context(|| format!("the population has no member `{id}`"))
}

/// The call's output: the particle Table, each attribute's column in the encoding its kernel
/// stores, each forwarded member as the population's data holds it.
pub(super) fn output_contract(
    table: &Table,
    plan: &ParticleSystemPlan,
    attributes: &[(super::Attribute, AttributeColumn)],
) -> Result<OutputSlotContract> {
    let members = (table.members().iter())
        .map(|member| {
            if is_shape_member(member) {
                return shape_member_contract();
            }
            let slot_type = member.slot_type.as_leaf().with_internal_context(|| {
                format!("the particle Table's member `{}` is no column", member.id)
            })?;
            // A column its kernels store, rather than its population's as it is.
            let stored = match member.role {
                Some(Role::Element(role)) => plan.table_column(role).filter(|holding| {
                    column_of(attributes, &holding.key)
                        .is_ok_and(|column| !matches!(column, AttributeColumn::Population(_)))
                }),
                _ => None,
            };
            let contract = match stored {
                Some(attribute) => OutputSlotContract::column(
                    member.id.clone(),
                    slot_type.clone(),
                    attribute_stored(attribute.encoding)?,
                    attribute_domain(attribute.encoding),
                ),
                None => OutputSlotContract::new(
                    member.id.clone(),
                    slot_type.clone(),
                    ProducedEncoding::AtRuntime,
                ),
            };
            Ok(match &member.role {
                Some(role) => contract.with_role(role.clone()),
                None => contract,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(OutputSlotContract::bundle(
        SlotId::new("particles")?,
        BundleContract::new(members, true)?,
    ))
}

pub(super) struct CalleeParts<'a> {
    pub source: &'a SystemSource<'a>,
    pub plan: &'a ParticleSystemPlan,
    pub population: &'a Table,
    pub seeded: &'a [(AttributeKey, SlotId)],
    pub attributes: &'a [(super::Attribute, AttributeColumn)],
    pub output_table: &'a Table,
    pub interface: &'a Interface,
    pub bound_types: &'a BoundTypes,
    /// The arguments of its rules' inputs, each feeding an input or a leaf of the function wired
    /// into one.
    pub rule_arguments: &'a [RuleArgument],
    pub renderer_filters: &'a [ParticleFilter],
}

/// The callee: its step half reads each attribute's state 1 step ago, updates it with the update
/// kernel and writes it; its output half reads each 0 steps ago into the particle Table.
pub(super) fn callee_graph(parts: CalleeParts) -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let (positional, roles) =
        graph.declare_parameters(&parts.interface.inputs, parts.bound_types)?;
    let parameters = parameters_by_slot(parts.interface, positional);
    let population = parameter(&parameters, "population")?;
    let rule_arguments = rule_arguments_from(parts.rule_arguments, &parameters)?;
    let frame_delta = roles
        .producer_of(&InheritedRole::Clock(ClockRole::FrameDelta))
        .internal_context("a particle system's callee reads its frame delta")?;

    let member = |graph: &mut HirGraph, id: &SlotId| -> Result<OutputPin<TypedAtConstruction>> {
        let mut member = HirBundleMember::new(Bundle::clone(parts.population), id)?;
        member.bundle.connect(population.clone())?;
        Ok(graph.add_node(member))
    };
    let birth = population_birth(parts.plan)?;
    let columns = population_columns(parts.source, birth)?;
    let mut column_producers = Vec::new();
    for key in columns {
        let (_, id) = (parts.seeded.iter())
            .find(|(seeded, _)| seeded == key)
            .internal_context("a population's seeded attribute without its column")?;
        column_producers.push((key, member(&mut graph, id)?));
    }
    let row_count = {
        let mut count = HirRowCount::new(parts.population.clone())?;
        count.table.connect(population.clone())?;
        graph.add_node(count)
    };

    // The seed arguments every seeding kernel shares: keyed alike, the states re-seed
    // together.
    let seed_kernels = (parts.attributes.iter())
        .filter(|(_, column)| !matches!(column, AttributeColumn::Population(_)))
        .map(|(attribute, column)| {
            let kernel = seed_kernel(parts.source, parts.plan, &attribute.key)?;
            Ok((attribute, column, kernel))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut seed_arguments: Vec<(String, OutputPin<TypedAtConstruction>)> =
        vec![(ROW_COUNT.to_owned(), row_count.into_output_pin())];
    // Named as the seeding kernels bind them.
    for (key, binding) in (seed_kernels.iter()).flat_map(|(_, _, kernel)| &kernel.column_bindings) {
        if seed_arguments.iter().any(|(name, _)| name == binding) {
            continue;
        }
        let (_, producer) = (column_producers.iter())
            .find(|(seeded, _)| *seeded == key)
            .with_internal_context(|| format!("a population's column giving {key:?}"))?;
        seed_arguments.push((binding.clone(), producer.clone()));
    }
    // A seeding kernel drawing random numbers seeds their streams with the placement too: a
    // seed argument, so another placement seeds the population again.
    if let Some(placement) = roles.producer_of(&InheritedRole::Placement) {
        seed_arguments.push((PLACEMENT.to_owned(), placement));
    }
    let init_inputs: Vec<&BoundInput> = (seed_kernels.iter())
        .flat_map(|(_, _, kernel)| &kernel.bound_inputs)
        .collect();
    for input in &init_inputs {
        if !seed_arguments.iter().any(|(name, _)| *name == input.name) {
            seed_arguments.push((input.name.clone(), rule_argument(&rule_arguments, input)?));
        }
    }
    // Seeded together, so an edit of one Init rule seeds the whole population again, never one
    // attribute while the others keep running.
    let state_ids: Vec<StateId> = (seed_kernels.iter())
        .filter_map(|(_, column, _)| match column {
            AttributeColumn::State(id) => Some(*id),
            AttributeColumn::Seeded | AttributeColumn::Population(_) => None,
        })
        .collect();
    let mut states = Vec::new();
    let mut seeded = Vec::new();
    for (attribute, column, kernel) in &seed_kernels {
        let seed = seed_graph(kernel, attribute.encoding, &seed_arguments)?;
        match column {
            AttributeColumn::State(id) => states.push((
                attribute.key.clone(),
                buffer_state(*id, attribute.encoding, seed, &seed_arguments, &state_ids)?,
            )),
            AttributeColumn::Seeded => {
                let mut seed = seed;
                for (name, argument) in &seed_arguments {
                    seed.input_pin(name)?.connect(argument.clone())?;
                }
                seeded.push((attribute.key.clone(), graph.add_node(seed).output_pin()?));
            }
            AttributeColumn::Population(_) => {}
        }
    }

    // The step half.
    let attribute_producer =
        |graph: &mut HirGraph, key: &AttributeKey, steps_ago: i64| -> Result<_> {
            let (_, column) = (parts.attributes.iter())
                .find(|(attribute, _)| attribute.key == *key)
                .with_internal_context(|| format!("{key:?} is not stored"))?;
            match column {
                AttributeColumn::Population(id) => member(graph, id),
                AttributeColumn::Seeded => (seeded.iter())
                    .find(|(seeded_key, _)| seeded_key == key)
                    .map(|(_, producer)| producer.clone())
                    .with_internal_context(|| format!("{key:?} was not seeded")),
                AttributeColumn::State(_) => {
                    let (_, state) = (states.iter())
                        .find(|(state_key, _)| state_key == key)
                        .with_internal_context(|| format!("{key:?} has no state"))?;
                    Ok(state.read(graph, steps_ago))
                }
            }
        };
    if !states.is_empty() {
        let kernels = update_kernels(parts.source, parts.plan)?;
        // Each read once: a second read of a state 1 step ago would stop the state lending its
        // buffer to the write (`276-State Entry Lending.md`).
        let mut attributes = AttributeBuffers::new();
        for (key, _) in &kernels.first().attribute_bindings {
            attributes.insert(key.clone(), attribute_producer(&mut graph, key, 1)?);
        }
        let dt = seconds(&mut graph, frame_delta)?;
        add_update(
            &mut graph,
            (parts.source, parts.plan),
            &kernels,
            &rule_arguments,
            (&mut attributes, &Alive::Rows(row_count)),
            |graph, kernel, part| {
                let mut pass = kernel.population_pass(part.label(), row_count)?;
                if takes_field(&pass, "dt") {
                    pass.input_pin("dt")?.connect(dt)?;
                }
                connect_random_seeds(&mut pass, |role| roles.producer_of(role))?;
                kernel.connect_inputs(graph, &mut pass, |input| {
                    rule_argument(&rule_arguments, input)
                })?;
                Ok(pass)
            },
        )?;
        for (key, state) in &states {
            state.write(&mut graph, attribute_buffer(&attributes, key)?);
        }
    }

    // The output half.
    let particles = {
        let mut bundle = HirBundle::new(Bundle::clone(parts.output_table));
        for member_type in parts.output_table.members() {
            if is_shape_member(member_type) {
                bundle
                    .input_pin(member_type.id.as_str())?
                    .connect(graph.add_node(HirConstant::new(parts.source.shape)))?;
                continue;
            }
            let holding = match member_type.role {
                Some(Role::Element(role)) => parts.plan.table_column(role),
                _ => None,
            };
            let producer = match holding {
                Some(attribute) => attribute_producer(&mut graph, &attribute.key, 0)?,
                None => member(&mut graph, &member_type.id)?,
            };
            bundle
                .input_pin(member_type.id.as_str())?
                .connect(producer)?;
        }
        graph.add_node(bundle)
    };
    let particles = particles.into_output_pin();
    // In its interface's order, which a call's outputs are matched by.
    graph.add_output("particles", particles.clone());
    // Its one source is its population.
    let population = population_birth(parts.plan)?.source.id();
    for (index, filter) in parts.renderer_filters.iter().enumerate() {
        let sources = if filter.passes_source(population) {
            DrawnSources::AllOfThem
        } else {
            DrawnSources::NoneOfThem
        };
        let drawn = drawn_particles(
            &mut graph,
            parts.output_table,
            parts.plan,
            particles.clone(),
            sources,
            filter,
            parts.source.dimension,
        )?;
        graph.add_output(drawn_output_id(index).as_str(), drawn);
    }
    Ok(graph)
}

/// A state's seed: `kernel` writing a zeroed buffer of `encoding`, one invocation per row, its
/// bindings fed by the seed's parameters, named as in `arguments`.
fn seed_graph(
    kernel: &Kernel,
    encoding: Encoding,
    arguments: &[(String, OutputPin<TypedAtConstruction>)],
) -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let parameters: Vec<(String, OutputPin<TypedAtConstruction>)> = (arguments.iter())
        .map(|(name, argument)| {
            let parameter = graph.add_parameter_dyn(name.clone(), argument.pin_type());
            (name.clone(), parameter)
        })
        .collect();
    let parameter = |name: &str| {
        (parameters.iter())
            .find(|(candidate, _)| candidate == name)
            .map(|(_, parameter)| parameter.clone())
            .with_internal_context(|| format!("the seed takes no `{name}`"))
    };
    let row_count = parameter(ROW_COUNT)?.try_typed::<DtyCount>()?;
    let zeroed = {
        let zeroed = HirZeroedBuffer::new(
            attribute_stored(encoding)?,
            BufferLengthSlot::count(row_count),
        )?;
        graph.add_node(zeroed)
    };
    let (_, binding) = (kernel.attribute_bindings.first())
        .internal_context("a seeding kernel binding no attribute")?;
    let pass = {
        let mut pass = kernel.population_pass("particle seed", row_count)?;
        pass.input_pin(binding)?.connect(zeroed)?;
        for (_, name) in &kernel.column_bindings {
            kernel.connect_array(&mut pass, name, parameter(name)?)?;
        }
        kernel.connect_inputs(&mut graph, &mut pass, |input| parameter(&input.name))?;
        connect_random_seeds(&mut pass, |role| match role {
            InheritedRole::Placement => parameter(PLACEMENT).ok(),
            _ => None,
        })?;
        graph.add_node(pass)
    };
    graph.set_output(pass.output_pin_named(binding)?);
    Ok(graph)
}
