//! Coollab's frontend to the `compiler` crate: it turns the state the user
//! authored in the UI - the node library, node graphs, layers, switchers - into
//! the `compiler::data_graph::DataGraph` that `compiler` compiles. Everything
//! here is Coollab-specific by definition; anything app-agnostic belongs in
//! `compiler`.
//!
//! Today that is the node library (`nodeslib`), the translation of an authored
//! graph into a `DataGraph` (`ui_graph`), plus the disabled layer stack.

// The layer/linker stack is disabled pending its full redesign (it predates the
// IR design and its only consumer, editor-dioxus, is excluded from the
// workspace). The files are kept intact for reference; they target APIs from
// before the composite-node model, so re-enabling them means updating them.
// pub mod compile_switcher;
// pub mod link;
// TODO(Compiler) should be public?
pub mod nodeslib;
pub mod ui_graph;
