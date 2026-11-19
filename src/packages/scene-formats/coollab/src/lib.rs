//! Coollab's own scene formats: the node graph the user authors on the canvas
//! (`ui_graph`), the scenes defined in Rust (`built_in`: a DataNode of
//! `compiler` built against the types its placement binds), one day the
//! layer stack, the timeline, the mixer. Each turns what the user authored,
//! or what the build defines, into the `compiler::data_graph::DataGraph` that
//! `compiler` compiles. Everything here is Coollab-specific by definition;
//! what any app would want belongs in `compiler` or `scene-format`. See
//! `214-Scene Formats.md`.

mod built_in;
pub mod ui_graph;

pub use built_in::{BuiltInScene, BuiltInSource, built_in_scenes};
