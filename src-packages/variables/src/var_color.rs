use super::variable::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Color {
    pub data: ColorData,
    pub metadata: ColorMetadata,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
/// sRGB Straight Alpha
pub struct ColorData {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32, // TODO store as uint8 instead? Since we are gonna send them to the UI anyways which expects 8bit per channel (at least for the default color input)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ColorMetadata {
    pub default: ColorData,
    pub identity: Option<ColorData>,
}

impl Default for ColorMetadata {
    fn default() -> Self {
        Self {
            default: ColorData {
                r: 0.,
                g: 0.,
                b: 0.,
                a: 1.,
            },
            identity: None,
        }
    }
}

#[typetag::serde]
impl VariableContent for Color {
    fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.data)
    }

    fn glsl_type_as_string(&self) -> &'static str {
        "vec4"
    }

    fn eval_uniform_in_glsl(&self, name: &str) -> String {
        name.to_string()
    }

    fn as_f64(&self) -> Option<f64> {
        None
    }
}
