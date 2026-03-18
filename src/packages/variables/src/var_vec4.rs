use super::variable::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vec4 {
    pub data: Vec4Data,
    pub metadata: Vec4Metadata,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[repr(C)] // Needed to send the data to the shader
pub struct Vec4Data(pub glam::Vec4);

impl Vec4Data {
    pub const ZERO: Self = Self(glam::Vec4::ZERO);

    pub fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self(glam::Vec4::new(x, y, z, w))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vec4Metadata {
    pub default: glam::Vec4,
    pub identity: Option<glam::Vec4>,
    pub min: Option<glam::Vec4>,
    pub max: Option<glam::Vec4>,
}

impl Default for Vec4Metadata {
    fn default() -> Self {
        Self {
            default: glam::Vec4::ZERO,
            identity: None,
            min: None,
            max: None,
        }
    }
}

#[typetag::serde]
impl VariableContent for Vec4 {
    fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.data.0)
    }

    fn glsl_type(&self) -> &'static str {
        "vec4"
    }

    fn as_f64(&self) -> Option<f64> {
        None
    }
}
