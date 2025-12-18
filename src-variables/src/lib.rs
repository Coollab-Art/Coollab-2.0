use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub trait VariableData {
    fn set_in_uniform_buffer(); // It's more complicated than that. A Color Gradient needs to set a whole 1D Texture
    fn set_in_lua_script();
    fn get_from_lua_script();
}

struct FloatMetadata {
    min: f32,
    max: f32,
    has_min: bool,
    has_max: bool,
    is_slider: bool,
    is_logarithmic: bool,
}

pub struct FloatVariable {
    data: f32,
    metadata: FloatMetadata,
}

pub struct BoolVariable {
    data: bool,
}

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
