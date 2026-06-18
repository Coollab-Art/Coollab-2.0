//! IrGraph tests parked here are skipped by default (their folder
//! contains a `failing` segment - see `TestSpec::is_in_failing_folder`). Use
//! for graphs that don't render correctly yet so the test still lives
//! alongside the broken code without breaking CI. Promote out of `failing/`
//! to the appropriate `atomic/` or `complex/` folder once the bug is fixed.

use crate::irgraph_tests;

irgraph_tests!();
