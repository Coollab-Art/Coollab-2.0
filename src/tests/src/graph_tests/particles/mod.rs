//! Particle systems (`compiler::particles`): a population stepped by rules read from rule files,
//! or a pool its spawners give birth to, drawn as sprites. The fixture rules in `rules/` are the
//! tests' own, not the shipped ones.

use crate::graph_tests;

graph_tests!(
    burst_beyond_capacity {
        test_first_run,
        test_second_run
    },
    falling_words,
    finishing,
    finishing_in_a_substep,
    growing_pool {
        test_from_eight_slots,
        test_from_plenty
    },
    kept_in_a_circle,
    kept_in_a_circle_read_back,
    random_streams {
        test_first_run,
        test_second_run
    },
    spray {
        test_first_run,
        test_second_run
    },
    substepped_words,
    thrown_words,
    two_sprays
);
