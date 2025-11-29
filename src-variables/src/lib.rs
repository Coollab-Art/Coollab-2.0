use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// sRGB, range [0, 1], straight alpha
#[derive(Serialize, Deserialize, Clone)]
pub struct ColorAndAlpha {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ColorStop {
    pub position: f32,
    pub color: ColorAndAlpha,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ColorGradient {
    pub stops: Vec<ColorStop>, // Always sorted by stop.position
}

impl Default for ColorGradient {
    fn default() -> Self {
        ColorGradient {
            stops: vec![
                ColorStop {
                    position: 0.0,
                    color: ColorAndAlpha {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                    },
                },
                ColorStop {
                    position: 1.0,
                    color: ColorAndAlpha {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    },
                },
            ],
        }
    }
}

#[derive(Default)]
pub struct VariablesStore {
    variables: HashMap<String, ColorGradient>,
}
impl VariablesStore {
    pub fn get(&self, name: impl AsRef<str>) -> Option<&ColorGradient> {
        self.variables.get(name.as_ref())
    }
    pub fn set(&mut self, name: String, value: ColorGradient) {
        self.variables.insert(name, value);
    }
}
