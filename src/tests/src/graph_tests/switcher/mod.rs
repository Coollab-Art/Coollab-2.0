//! Graph tests for `DtnSwitcher` - the Launchpad node, which picks one of
//! several scenes and optionally crossfades between them.
//!
//! `selects_scene` covers the selection itself, including the modulo wrap an
//! unmapped MIDI button relies on. `transition` covers the crossfade, which is
//! the only thing here that depends on *time* - so it drives the selector from
//! the clock rather than from a variable the harness sets once.

use crate::graph_tests;

graph_tests!(selects_scene, transition,);
