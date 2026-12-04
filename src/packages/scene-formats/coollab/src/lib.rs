//! Coollab's own scene formats: the node graph the user authors on the canvas
//! (`ui_graph`, a scene of its own through `GraphScene`: its Input and
//! Output UiNodes are its interface, so a graph places another, and its
//! Value UiNodes values local to it), the scenes
//! defined in Rust (`built_in`: a HirNode of `compiler` built against what
//! its placement binds - its generic inputs' types, the scenes picked for
//! its function slots), the particle rule files (`particle_rule`: a json5
//! and a wgsl block, read into what `compiler::particles` reflects), the
//! Brick files (`brick`: a json5 and a wgsl block, a scene placed as the
//! ValueFunction its code computes), the modules Bricks import (`module`), the
//! particle scene (`particle_scene`: a UiGraph whose Rule UiNodes and
//! population make one particle system, its renderers drawing it), one day
//! the layer stack, the timeline, the mixer. The two scenes authored as a
//! graph of UiNodes (`AuthoredSceneKind`) decide which UiNodes each holds
//! (`UiNodeKind::may_be_placed_in`).
//! Each turns what the user authored, or what the build defines, into the
//! `compiler::hir_graph::HirGraph` that `compiler` compiles. Everything
//! here is Coollab-specific by definition; what any app would want belongs
//! in `compiler` or `scene-format`. See `214-Scene Formats.md`.

mod brick;
mod built_in;
mod declared_code;
mod default_function;
mod graph_scene;
mod graph_template;
mod module;
mod particle_rule;
mod particle_scene;
pub mod ui_graph;
mod ui_node_kind;

pub use brick::{Brick, BrickSource, BrickText, ParsedBrick, function_output_name, read_brick};
pub use built_in::{Audience, BuiltInScene, BuiltInSource, built_in_scenes, scene_for_quick_fix};
pub use default_function::{
    DefaultFunctions, fits_in_place_of_default, placed_output_type, places_a_function,
    role_default_function, role_default_types, type_default_function,
};
pub use graph_scene::{GraphScene, graph_interface, sort_in_interface_order};
pub use graph_template::GraphTemplate;
pub use module::ModuleText;
pub use particle_rule::{
    ParticleRuleFile, ParticleRuleText, RuleId, read_particle_rule, rule_pins,
};
pub use particle_scene::{ParticleRules, ParticleScene, ParticleSceneSettings, ParticleScenes};
pub use ui_node_kind::{
    AuthoredSceneKind, EntryKind, GRAPH_UI_NODE_PIN, InheritedInputDeclaration, InputDeclaration,
    IntrinsicUiNodeEntry, OutputDeclaration, PlacedAs, PlacedScene, RuleCall, ShownValueType,
    TableOfParticlesDeclaration, TableUse, UiNodeKind, VALUE_INPUT, ValueDeclaration,
    inherited_input_name, intrinsic_ui_node_entries, intrinsic_ui_node_entry,
    own_ui_node_value_key, value_input_id,
};
