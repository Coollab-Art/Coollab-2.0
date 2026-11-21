//! Particle systems (`compiler::particles`): a population stepped by rules read from rule files,
//! or a pool its spawners give birth to, drawn as sprites. The fixture rules in `rules/` are the
//! tests' own, not the shipped ones.

use crate::graph_tests;

graph_tests!(
    burst_beyond_capacity,
    falling_words,
    growing_pool {
        test_from_eight_slots,
        test_from_plenty
    },
    kept_in_a_circle,
    kept_in_a_circle_read_back,
    spray,
    substepped_words,
    thrown_words,
    two_sprays
);
