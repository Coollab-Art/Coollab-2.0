use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vector2Value(#[schemars(with = "[f64; 2]")] pub glam::DVec2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vector2Metadata {
    #[schemars(with = "[f64; 2]")]
    pub default: glam::DVec2,
    #[schemars(with = "Option<[f64; 2]>")]
    pub identity: Option<glam::DVec2>,
    #[schemars(with = "Option<[f64; 2]>")]
    pub min: Option<glam::DVec2>,
    #[schemars(with = "Option<[f64; 2]>")]
    pub max: Option<glam::DVec2>,
}

impl Vector2Metadata {
    pub fn default_value(&self) -> Vector2Value {
        Vector2Value(self.default)
    }
}

impl Default for Vector2Metadata {
    fn default() -> Self {
        Self {
            default: glam::DVec2::new(0.0, 0.0),
            identity: None,
            min: None,
            max: None,
        }
    }
}
