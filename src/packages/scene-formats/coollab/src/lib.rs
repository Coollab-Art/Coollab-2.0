//! Coollab's own scene formats: the node graph the user authors on the canvas
//! (`ui_graph`, a scene of its own through `GraphScene`: its Input and
//! Output UiNodes are its interface, so a graph places another, and its
//! Value UiNodes values local to it), the scenes
//! defined in Rust (`built_in`: a HirNode of `compiler` built against what
//! its placement binds - its generic inputs' types, the scenes fed to
//! its function inputs), the Brick files (`brick`: a json5 and a wgsl block,
//! a scene placed as the ValueFunctions its code computes, whose outputs
//! playing simulation roles a particle scene places as a rule, read into
//! what `compiler::particles` reflects), the modules Bricks import
//! (`module`), the Math Expression (`expression`: a line of WGSL a UiNode holds, placed as the
//! Brick it makes), Audio Levels (`audio_levels`: the bands a UiNode holds, placed as the scene
//! of their levels it makes), the particle scene (`particle_scene`: a UiGraph whose Rule UiNodes and
//! population make one particle system, its renderers drawing it), the Switcher
//! (`switcher`: a grid of clips, each layer a row picking one column and switching through its
//! transition, the layers composited bottom to top through their blends), one day the timeline,
//! the mixer. The kinds of scene a user authors (`AuthoredSceneKind`) decide which UiNodes and
//! placements each holds (`UiNodeKind::may_be_placed_in`).
//! Each turns what the user authored, or what the build defines, into the
//! `compiler::hir_graph::HirGraph` that `compiler` compiles. Everything
//! here is Coollab-specific by definition; what any app would want belongs
//! in `compiler` or `scene-format`. See `214-Scene Formats.md`.

mod audio_levels;
mod brick;
mod built_in;
mod declared_code;
mod default_function;
mod expression;
mod feeding_output;
mod graph_scene;
mod graph_template;
mod module;
mod particle_scene;
mod switcher;
pub mod ui_graph;
mod ui_node_kind;

pub use audio_levels::{AudioBand, AudioBands, BandId, NewBand};
pub use brick::{
    Brick, BrickOutput, BrickSource, BrickText, ParsedBrick, read_brick, read_rule_source,
};
pub use built_in::{
    Audience, BuiltInScene, BuiltInSource, DrawnBy, SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ,
    SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ, SPECTRUM_OUTPUT, WAVEFORM_OUTPUT, built_in_scenes,
    default_particle_renderer, scene_for_quick_fix, spectrum_built_in, spectrum_frequency_in_hertz,
    spectrum_position, waveform_built_in,
};
pub use default_function::{
    DefaultFunctions, fits_in_place_of_default, has_no_function_unwired, picker_defaults_arriving,
    places_a_function, with_stand_in_functions,
};
pub use expression::ExpressionDeclaration;
pub use feeding_output::{FedInput, output_feeding};
pub use graph_scene::{GraphScene, graph_interface, sort_in_interface_order};
pub use graph_template::GraphTemplate;
pub use module::ModuleText;
#[cfg(any(test, feature = "test-support"))]
pub use module::shipped_modules;
pub use particle_scene::{
    HeldRule, ParticleRules, ParticleScene, ParticleSceneSettings, ParticleScenes, RuleReflection,
};
pub use scene_format::PlacedAs;
pub use switcher::{
    BLEND_INPUT, Clip, GridCell, GridColumn, GridColumnId, Layer, LayerFunctionInput, LayerId,
    SELECTION_INPUT, Switcher, SwitcherScene, SwitcherSettings, TRANSITION_DURATION_INPUT,
    TRANSITION_INPUT, blend_input, default_blend, default_transition, layer_function_inputs,
    layer_inputs, selection_input_id, selection_options, selection_value, transition_input,
    winning_clip_of_each_cell,
};
pub use ui_node_kind::{
    AuthoredSceneKind, CompileTimeValues, DEFAULT_FUNCTION_INPUT, EntryToPlace, GRAPH_UI_NODE_PIN,
    HoldsPlaced, InheritedInputDeclaration, InlineScene, InputDeclaration, IntrinsicUiNodeEntry,
    NestedUiPlacement, OutputDeclaration, PinsFrom, Placement, PlacementTarget, Placing,
    ShownValueType, StoredKind, TableOfParticlesDeclaration, TableUse, UiNodeKind, UiNodeKindOf,
    VALUE_INPUT, ValueDeclaration, default_function_input, inherited_input_name,
    intrinsic_ui_node_entries, intrinsic_ui_node_entry, own_ui_node_value_key,
    rule_placed_as_a_scene_error, value_input_id,
};
