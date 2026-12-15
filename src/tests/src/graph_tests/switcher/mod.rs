//! Graph tests for `HirSwitcher` - one layer of a Switcher, which shows one
//! of several clips and optionally crossfades between them.
//!
//! `selects_scene` covers the selection itself, an empty cell included.
//! `transition` covers the crossfade, and `clip_time_under_restart` a clip's
//! own clock, restarted on its return: both depend on *time*, so they drive
//! the selection from the clock rather than from an input the harness gives
//! once.
//! `radiance_and_color_scenes` covers what it shows: a `Color`, a scene giving
//! `Radiance` tonemapped.

use crate::graph_tests;

graph_tests!(
    clip_time_under_restart,
    radiance_and_color_scenes,
    selects_scene,
    transition,
);
