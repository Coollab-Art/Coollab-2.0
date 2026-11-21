//! Particle systems (`compiler::particles`): a population stepped by rules read from rule files,
//! drawn as sprites. The fixture rules in `rules/` are the tests' own, not the shipped ones.

use crate::graph_tests;

graph_tests!(
    falling_words,
    kept_in_a_circle,
    kept_in_a_circle_read_back,
    substepped_words,
    thrown_words
);
