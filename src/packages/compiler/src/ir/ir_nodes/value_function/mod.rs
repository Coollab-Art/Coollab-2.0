//! A ValueFunction, code its consumer splices into its own shader. Like `bundle`, it mirrors no
//! `runtime` operation: it exists only until its consumer expands, and lowers to nothing.

mod hir_value_function;

pub use hir_value_function::*;
