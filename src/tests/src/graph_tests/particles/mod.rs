//! Particle systems (`compiler::particles`): a population stepped by rules read from rule files,
//! drawn as sprites. The fixture rules in `rules/` are the tests' own, not the shipped ones.

use crate::graph_tests;

graph_tests!(falling_words, substepped_words, thrown_words);
