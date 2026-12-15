//! What placing a scene somewhere sets on it, whatever the format of the scene placed.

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
