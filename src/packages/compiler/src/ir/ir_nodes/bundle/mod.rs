//! The DataNodes making and reading a Bundle. Unlike the other folders, these
//! mirror no `runtime` operation: a Bundle exists only until codegen, which
//! flattens it into its simple parts' operands (`SlotType::leaves`), so they
//! lower to operands.

mod dtn_bundle;
mod dtn_bundle_member;

pub use dtn_bundle::*;
pub use dtn_bundle_member::*;
