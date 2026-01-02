use super::*;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vec2 {
    pub data: Vec2Data,
    pub metadata: Vec2Metadata,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[repr(C)] // Needed to send the data to the shader
pub struct Vec2Data(pub glam::Vec2);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vec2Metadata {
    pub default: glam::Vec2,
    pub min: glam::Vec2,
    pub max: glam::Vec2,
}

impl Default for Vec2Metadata {
    fn default() -> Self {
        Self {
            default: glam::Vec2::new(0.0, 0.0),
            min: glam::Vec2::new(0.0, 0.0),
            max: glam::Vec2::new(1.0, 1.0),
        }
    }
}

#[typetag::serde]
impl VariableContent for Vec2 {
    fn debug(&self) -> String {
        format!("Vec2: {}", self.data.0)
    }

    fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.data.0)
    }

    fn glsl_type_as_string(&self) -> &'static str {
        "vec2"
    }

    fn eval_uniform_in_glsl(&self, name: &str) -> String {
        name.to_string()
    }
}
