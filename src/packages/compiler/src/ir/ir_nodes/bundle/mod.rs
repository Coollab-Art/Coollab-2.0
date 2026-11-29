//! The HirNodes making and reading a Bundle. Unlike the other folders, these
//! mirror no `runtime` operation: a Bundle exists only until codegen, which
//! flattens it into its leaf parts' operands (`SlotType::leaves`), so they
//! lower to operands.

mod hir_bundle;
mod hir_bundle_member;

pub use hir_bundle::*;
pub use hir_bundle_member::*;
