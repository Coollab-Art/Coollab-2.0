//! JSON Schema stand-ins for the argument types that come from crates which
//! do not derive `JsonSchema` - `egui`'s geometry, `egui-noodle`'s pins, a
//! particle scene's dimension.
//! Each mirrors the serde representation of the type it stands for exactly,
//! since the schema is a promise about what `POST /command` accepts.

#![expect(
    dead_code,
    reason = "read by the `JsonSchema` derive only; nothing constructs them"
)]

use crate::document::AuthoredId;
use schemars::JsonSchema;

/// `egui::Pos2` and `egui::Vec2`, which serde writes as `{"x": .., "y": ..}`.
#[derive(JsonSchema)]
#[schemars(rename = "Xy")]
pub struct Xy {
    pub x: f32,
    pub y: f32,
}

/// `egui_noodle::OutPin<AuthoredId>`.
#[derive(JsonSchema)]
#[schemars(rename = "OutPin")]
pub struct OutPin {
    pub node: AuthoredId,
    /// A stable hash of the output's name (`output_id`).
    pub output: u64,
}

/// `egui_noodle::InPin<AuthoredId>`.
#[derive(JsonSchema)]
#[schemars(rename = "InPin")]
pub struct InPin {
    pub node: AuthoredId,
    /// A stable hash of the ISF input's `NAME` - see `document::input_id`.
    pub input: u64,
}

/// `egui_noodle::Wire<AuthoredId>`.
#[derive(JsonSchema)]
#[schemars(rename = "Wire")]
pub struct Wire {
    pub from: OutPin,
    pub to: InPin,
}

/// `egui_noodle::NodeMove<AuthoredId>`.
#[derive(JsonSchema)]
#[schemars(rename = "NodeMove")]
pub struct NodeMove {
    pub id: AuthoredId,
    /// Graph space, the node's new top-left corner.
    pub to: Xy,
}

/// `compiler::particles::Dimension`, which serde writes as `"two"` or
/// `"three"`.
#[derive(JsonSchema)]
#[schemars(rename = "Dimension")]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    Two,
    Three,
}

/// `compiler::BakeSetting`, which serde writes as `"auto"`, `"always"` or `"never"`.
#[derive(JsonSchema)]
#[schemars(rename = "BakeSetting")]
#[serde(rename_all = "snake_case")]
pub enum BakeSetting {
    Auto,
    Always,
    Never,
}

/// `coollab_formats::PlacedAs`, which serde writes as `"scene"` or `"pack"`.
#[derive(JsonSchema)]
#[schemars(rename = "PlacedAs")]
#[serde(rename_all = "snake_case")]
pub enum PlacedAs {
    Scene,
    Pack,
}

/// `coollab_formats::ParticleSceneSettings`.
#[derive(JsonSchema)]
#[schemars(rename = "ParticleSceneSettings")]
pub struct ParticleSceneSettings {
    pub dimension: Dimension,
    pub shape: ParticleShape,
}

/// `compiler::particles::ParticleShape`, which serde writes as `"disk"` or
/// `"square"`.
#[derive(JsonSchema)]
#[schemars(rename = "ParticleShape")]
#[serde(rename_all = "snake_case")]
pub enum ParticleShape {
    Disk,
    Square,
}
