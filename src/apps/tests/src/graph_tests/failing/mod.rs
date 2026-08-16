//! Graph tests parked here are skipped by default (their group is
//! `failing` - see `TestDef::is_in_failing_group`). Use
//! for graphs that don't render correctly yet so the test still lives
//! alongside the broken code without breaking CI. Promote out of `failing/`
//! to the appropriate `atomic/` or `complex/` folder once the bug is fixed.

use crate::graph_tests;

graph_tests!();
