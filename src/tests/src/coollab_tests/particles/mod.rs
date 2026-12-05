//! The particle scene: its rules, its population, its implicit renderer, its
//! rules' filters, its packs and the shape of its particles, placed in a graph
//! scene.

use crate::coollab_tests;

coollab_tests!(
    coloured_by_source,
    ellipses,
    faded_over_life,
    falling_words,
    gravity_on_one_source,
    pack_colours_its_own,
    pack_with_its_renderers,
    pack_without_its_renderers,
    recoloured_when_old,
    rectangles,
    sized_over_life_by_keyframes,
    two_filtered_renderers
);
