//! A ValueFunction, code its consumer splices into its own shader. Like `bundle`, it mirrors no
//! `runtime` operation: it exists only until its consumer expands, and nothing lowers it.

mod captured;
mod converted;
mod hir_value_function;
mod rows;
#[cfg(test)]
mod tests;
mod unit_boundary;

pub use captured::HirCapturedFunction;
pub(crate) use converted::CONVERTED_INPUT;
pub use hir_value_function::*;
pub use rows::RowLayout;
pub(crate) use unit_boundary::verify_value_functions_stay_in_their_unit;
