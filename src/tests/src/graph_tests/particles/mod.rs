//! Particle systems (`compiler::particles`): a population stepped by rules read from rule files,
//! or a pool its spawners give birth to, drawn as sprites. The fixture rules in `rules/` are the
//! tests' own; `attractor`, `attractor_to_disk`, `boids`, `bouncing`, `burst_on_finishing`,
//! `collision_in_a_pool`, `color_from_image`, `constrained_to_disk`, `fireworks`, `fountain`,
//! `particles_from_image`, `pile`, `pile_at_default_bounciness`, `pile_in_one_pass`,
//! `pile_of_boxes`, `push_by_image`, `spawn_from_table` and `wrapping` read the shipped ones
//! (`res/Library`).

use crate::graph_tests;
use compiler::particles::{Dimension, ParticleRule, ParticleRuleInstance};
use coollab_formats::{read_rule_source, shipped_modules};
use runtime::{NodeId, UiNodePath};
use std::sync::Arc;

/// The rule file `text`, its imports resolved through the shipped modules, placed by the UiNode
/// `counter` in a 2D system, driving every role and filtering nothing.
pub(crate) fn rule_instance(counter: u64, text: &str) -> crate::Result<ParticleRuleInstance> {
    let rule = ParticleRule::new(read_rule_source(text, &shipped_modules())?)?;
    ParticleRuleInstance::new(
        UiNodePath::of_ui_node(NodeId::new(0, counter)),
        Arc::new(rule),
        Dimension::Two,
    )
}

/// A Table of type `table` with no row: each column an empty buffer of the encoding a particle
/// system stores it in - a role's, else what a Table's column of its type holds - for the branch
/// of a readback with no particle. Not a CSV of its header alone: a CSV holds no duration nor
/// opacity.
fn no_rows(table: &slots::Table) -> crate::Result<compiler::hir_graph::HirGraph> {
    use compiler::hir_graph::HirGraph;
    use compiler::ir::{BufferLengthSlot, HirBundle, HirZeroedBuffer};
    use compiler::particles::{Dimension, attribute_stored, role_encoding};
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
    pile_in_one_pass {
        test_first_run,
        test_second_run
    },
    pile_of_boxes {
        test_first_run,
        test_second_run
    },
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
