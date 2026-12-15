//! Placing a scene somewhere, whatever its format: what is set on it, and wiring what arrives at
//! its inputs into its call, the inputs nothing arrives at reading the values set on them.

mod place;
mod scene_placement;
mod wiring;

pub use place::{
    ImplicitInput, binding_of, is_stored_at_a_resolution_scale, output_stored_at,
    outputs_stored_at, plug_render_size, scaled_render_size,
};
pub use scene_placement::{
    Arrivals, InlineSource, NestedPlacement, Placed, PlacedAs, PlacingIn, ScenePlacement,
    ScenePlacementId,
};
pub use wiring::{
    PlacementWiring, Target, Wire, connect_and_plug, converted_producer, plug_unwired, read_member,
    unwired_image_data, wired_encoding, wired_slot_type,
};

use compiler::BakeSetting;
use slots::ResolutionScale;

/// The user's trade of a placement's image for speed.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
// 2.0.0-alpha.1 wrote neither field.
#[serde(default)]
pub struct QualityTrade {
    /// What it places renders at the render size of what holds it times this (its `render_size`
    /// role), and a function it outputs is stored at that size, read by every reader at full size.
    pub resolution_scale: ResolutionScale,
    /// Whether what reads a function it outputs reads it baked (`compiler::worth_baking`): the
    /// user's switch, where Auto's estimate is wrong.
    pub bake_setting: BakeSetting,
}
