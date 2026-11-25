//! The particle scene: its rules, its population, its implicit renderer, its
//! rules' filters and its packs, placed in a graph scene.

use crate::coollab_tests;

coollab_tests!(
    coloured_by_source,
    falling_words,
    gravity_on_one_source,
    pack_colours_its_own,
    pack_with_its_renderers,
    pack_without_its_renderers,
    recoloured_when_old,
    two_filtered_renderers
);
