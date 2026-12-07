//! Particle systems (`compiler::particles`): a population stepped by rules read from rule files,
//! or a pool its spawners give birth to, drawn as sprites. The fixture rules in `rules/` are the
//! tests' own; a test built from the shipped ones (`res/Library`) reads them through `shipped!`
//! and [`rule_instance`].

use crate::graph_tests;
use crate::graph_tests::add_shape_drawing;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, ParticleRule, ParticleRuleInstance,
    ParticleShape,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use compiler::table::HirSortRows;
use coollab_formats::{read_rule_source, shipped_modules};
use glam::DVec2;
use runtime::operations::prelude::{DataType, DtyColorImage};
use runtime::{NodeId, UiNodePath};
use slots::Table;
use slots::prelude::*;
use std::sync::Arc;

/// The rule file `text`, its imports resolved through the shipped modules, placed by the UiNode
/// `counter` in a 2D system, driving every role and filtering nothing.
pub(crate) fn rule_instance(counter: u64, text: &str) -> crate::Result<ParticleRuleInstance> {
    let rule = ParticleRule::new(read_rule_source(text, &shipped_modules())?)?;
    ParticleRuleInstance::new(ui_node_path(counter), Arc::new(rule), Dimension::Two)
}

/// The path of the UiNode `counter` of the test's graph.
pub(crate) fn ui_node_path(counter: u64) -> UiNodePath {
    UiNodePath::of_ui_node(NodeId::new(0, counter))
}

/// Each value input of each rule of `system` fed its value in `values`, by its rule's UiNode
/// counter and its slot, else its default.
pub(crate) fn feed_inputs(
    graph: &mut HirGraph,
    system: &mut HirParticleSystem,
    rules: &[ParticleRuleInstance],
    values: &[(u64, &str, Value)],
) -> crate::Result<()> {
    for rule in rules {
        let inputs = rule.reflected.inputs();
        for input in inputs.iter().filter(|input| !input.contract.compile_time) {
            let slot = &input.contract.id;
            let value = (values.iter())
                .find(|(counter, id, _)| ui_node_path(*counter) == rule.id && *id == slot.as_str())
                .map(|(_, _, value)| value.clone())
                .or_else(|| input.fields(Dimension::Two).default.clone())
                .expect("a rule's value input has a default");
            system
                .rule_input(&rule.id, slot)?
                .connect(graph.add_node(HirConstantDyn::new(value)))?;
        }
    }
    Ok(())
}

pub(crate) fn number(value: f64) -> Value {
    Value::Number(NumberValue(value))
}

pub(crate) fn vector(x: f64, y: f64) -> Value {
    Value::Vector2(Vector2Value(DVec2::new(x, y)))
}

pub(crate) fn percentage(value: f64) -> Value {
    Value::Percentage(PercentageValue(value))
}

/// The particle Table `build` adds to a graph, of the type it gives, drawn ([`draw`]).
pub(crate) fn drawn(
    shape: ParticleShape,
    build: impl FnOnce(&mut HirGraph) -> crate::Result<(OutputPin<TypedAtConstruction>, Table)>,
) -> crate::Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (particles, table) = build(&mut graph)?;
    let drawn = draw(&mut graph, particles, table, shape)?;
    graph.set_output(drawn);
    Ok(Box::new(graph))
}

/// The particle Table `build` adds to a graph, of the type it gives, read back ([`read_back`])
/// for a check to assert on.
pub(crate) fn read_back_particles(
    build: impl FnOnce(&mut HirGraph) -> crate::Result<(OutputPin<TypedAtConstruction>, Table)>,
) -> crate::Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (particles, table) = build(&mut graph)?;
    let read = read_back(&mut graph, particles, &table)?;
    graph.set_output(read);
    Ok(Box::new(graph))
}

/// `particles`, a particle Table of type `table`, drawn: each particle as `shape`, softened as
/// a Soft Shape is by default.
pub(crate) fn draw(
    graph: &mut HirGraph,
    particles: OutputPin<TypedAtConstruction>,
    table: Table,
    shape: ParticleShape,
) -> crate::Result<OutputPin<DtyColorImage>> {
    let mut sprites = HirParticleSprites::new(table)?;
    sprites.particles.connect(particles)?;
    sprites.sprite.connect(add_shape_drawing(graph, shape)?)?;
    plug_unwired_value_inputs_with_constants(graph, &mut sprites)?;
    Ok(graph.add_node(sprites))
}

/// `rows`, a Table of type `table` the GPU gives, read back whole (`HirReadBack`) and sorted by
/// `element_id`, the GPU appending rows in no fixed order.
pub(crate) fn read_back(
    graph: &mut HirGraph,
    rows: OutputPin<TypedAtConstruction>,
    table: &Table,
) -> crate::Result<OutputPin<TypedAtConstruction>> {
    let table_type = rows.pin_type().into_data_type()?;
    let readback = graph.add_node(HirReadBack::of(rows)?);
    // Nothing is read back before the readback lands, which a test, awaiting it, never shows:
    // the case without a Table gives an empty one.
    let mut sorted = HirMatchOption::new(
        table_type.clone(),
        table_type.clone(),
        Box::new(sorted_by_id(table, table_type)?),
        Box::new(no_rows(table)?),
    );
    sorted.option.connect(readback)?;
    Ok(graph.add_node(sorted))
}

/// The Table it is called with, sorted by `element_id`.
fn sorted_by_id(table: &Table, table_type: DataType) -> crate::Result<HirGraph> {
    let mut graph = HirGraph::new();
    let mut sorted = HirSortRows::new(table.clone());
    let table = graph.add_parameter_dyn("table", table_type);
    sorted.table.connect(table)?;
    sorted
        .key
        .connect(graph.add_node(HirConstant::new(TextValue("element_id".to_owned()))));
    sorted
        .descending
        .connect(graph.add_node(HirConstant::new(BoolValue(false))));
    let sorted = graph.add_node(sorted);
    graph.set_output(sorted);
    Ok(graph)
}

/// A Table of type `table` with no row: each column an empty buffer of the encoding a particle
/// system stores it in - a role's, else what a Table's column of its type holds - and each
/// table-wide member its default, for the branch of a readback with no particle. Not a CSV of
/// its header alone: a CSV holds no duration nor opacity.
fn no_rows(table: &Table) -> crate::Result<HirGraph> {
    use compiler::particles::{attribute_stored, role_encoding};
    use compiler::pin::InputPinGroup;
    use slots::{Bundle, ElementRole, Held, Role};
    use strum::IntoEnumIterator;
    let mut graph = HirGraph::new();
    let mut bundle = HirBundle::new(Bundle::clone(table));
    for column in table.columns() {
        let column_type = column.slot_type.column_type().expect("a Table's column");
        // A role's, or a column of a role's kind renamed: a lifetime read as `first`.
        let stored_as = |role| role_encoding(role, Dimension::Two);
        let stored = match column.role {
            Some(Role::Element(role)) => attribute_stored(stored_as(role))?,
            _ => match (ElementRole::iter().map(stored_as))
                .find(|encoding| encoding.value_type() == *column_type.value_type())
            {
                Some(encoding) => attribute_stored(encoding)?,
                None => match column_type.column_storage()? {
                    Held::Stored(stored) => stored,
                    Held::Value(encoding) => panic!("a column of {encoding:?} held in no buffer"),
                },
            },
        };
        let empty = HirZeroedBuffer::new(stored, BufferLengthSlot::elements(0))?;
        bundle
            .input_pin(column.id.as_str())?
            .connect(graph.add_node(empty))?;
    }
    // A particle Table's shape, whichever: no particle reads it.
    let table_wide =
        (table.members().iter()).filter(|member| member.slot_type.column_type().is_none());
    for member in table_wide {
        assert_eq!(
            member.slot_type.single_value_type(),
            Some(&slots::ValueType::Enum),
            "a particle Table's one table-wide member is its shape"
        );
        let options = ParticleShape::dropdown_options();
        let shape = Value::Enum(EnumValue::from_option(&options[0]));
        bundle
            .input_pin(member.id.as_str())?
            .connect(graph.add_node(HirConstantDyn::new(shape)))?;
    }
    let empty = graph.add_node(bundle);
    graph.set_output(empty);
    Ok(graph)
}

graph_tests!(
    attractor {
        test_first_run,
        test_second_run
    },
    attractor_to_disk,
    boids {
        test_first_run,
        test_second_run
    },
    bouncing {
        test_first_run,
        test_second_run
    },
    burst_beyond_capacity {
        test_first_run,
        test_second_run
    },
    burst_on_finishing {
        test_first_run,
        test_second_run
    },
    collision_in_a_pool {
        test_first_run,
        test_second_run
    },
    collision_in_a_pool_steady(check),
    color_from_image {
        test_first_run,
        test_second_run
    },
    colored_past_an_image {
        test_filtered_by_hand,
        test_filtered_by_hardware
    },
    constrained_to_disk,
    deaths_in_substeps,
    empty_table {
        test_spawned_from_it,
        test_its_population
    },
    falling_words,
    finishing,
    finishing_in_a_substep,
    finishing_of_age,
    fireworks {
        test_first_run,
        test_second_run
    },
    fountain {
        test_first_run,
        test_second_run
    },
    growing_pool {
        test_from_eight_slots,
        test_from_plenty
    },
    kept_in_a_circle,
    kept_in_a_circle_read_back,
    neighbors_found {
        test_in_a_population,
        test_in_a_pool
    },
    never_dying,
    particles_from_image {
        test_first_run,
        test_second_run
    },
    pixels_of_a_procedural_image,
    pile {
        test_first_run,
        test_second_run
    },
    pile_at_default_bounciness {
        test_first_run,
        test_second_run
    },
    pile_at_default_bounciness_settles(check),
    pile_in_one_pass {
        test_first_run,
        test_second_run
    },
    pile_in_one_pass_settles(check),
    pile_of_boxes {
        test_first_run,
        test_second_run
    },
    pile_of_boxes_settles(check),
    pile_settles(check),
    placements {
        test_first_run,
        test_second_run
    },
    push_by_image,
    push_by_image_near_the_edge,
    random_distributions,
    random_streams {
        test_first_run,
        test_second_run
    },
    rows_kept_at_birth,
    spawn_from_table {
        test_first_run,
        test_second_run
    },
    sprite_hardness,
    sprites_over_an_image,
    spray {
        test_first_run,
        test_second_run
    },
    substepped_words,
    thrown_words,
    two_sprays,
    wrapping {
        test_first_run,
        test_second_run
    }
);
