use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vec2Value(#[schemars(with = "[f64; 2]")] pub glam::DVec2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Vec2Metadata {
    pub default: glam::DVec2,
    pub identity: Option<glam::DVec2>,
    pub min: Option<glam::DVec2>,
    pub max: Option<glam::DVec2>,
}

impl Vec2Metadata {
    pub fn default_value(&self) -> Vec2Value {
        Vec2Value(self.default)
    }
}

impl Default for Vec2Metadata {
    fn default() -> Self {
        Self {
            default: glam::DVec2::new(0.0, 0.0),
            identity: None,
            min: None,
            max: None,
        }
    }
}
