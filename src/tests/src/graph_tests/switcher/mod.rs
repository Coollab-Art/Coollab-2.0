//! Graph tests for `HirSwitcher` - one layer of a Switcher, which shows one
//! of several clips and optionally crossfades between them.
//!
//! `selects_scene` covers the selection itself, an empty cell included.
//! `transition` covers the crossfade, which is
//! the only thing here that depends on *time* - so it drives the selector from
//! the clock rather than from an input the harness gives once.
//! `radiance_and_color_scenes` covers what it shows: a `Color`, a scene giving
//! `Radiance` tonemapped.

use crate::graph_tests;

graph_tests!(radiance_and_color_scenes, selects_scene, transition,);
