//! Coollab's own scene formats: the node graph the user authors on the canvas
//! (`ui_graph`), one day the layer stack, the timeline, the mixer. Each turns
//! what the user authored into the `compiler::data_graph::DataGraph` that
//! `compiler` compiles. Everything here is Coollab-specific by definition;
//! what any app would want belongs in `compiler` or `scene-format`. See
//! `214-Scene Formats.md`.

mod node_config;
pub mod ui_graph;

pub use node_config::NodeConfig;
