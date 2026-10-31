//! Coollab's frontend to the `compiler` crate: it turns the state the user
//! authored in the UI - the node library, node graphs, layers, switchers - into
//! the `compiler::data_graph::DataGraph` that `compiler` compiles. Everything
//! here is Coollab-specific by definition; anything app-agnostic belongs in
//! `compiler`.
//!
//! Today that is the node library (`scene_library`), an ISF with every file it
//! reads (`isf_source`), the translation of an authored graph into a
//! `DataGraph` (`ui_graph`), plus the disabled layer stack.

// The layer/linker stack is disabled pending its full redesign (it predates the
// IR design and its only consumer, editor-dioxus, is excluded from the
// workspace). The file is kept intact for reference; it targets APIs from
// before the composite-node model, so re-enabling it means updating it.
// pub mod link;
pub mod isf_source;
// TODO(Compiler) should be public?
pub mod scene_library;
pub mod ui_graph;
