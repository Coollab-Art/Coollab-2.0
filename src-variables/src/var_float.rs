use super::*;

// TODO create our own VARIABLE macro that does some of the boilerplate?
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Float {
    pub data: FloatData,
    pub metadata: FloatMetadata,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[repr(C)] // Needed to send the data to the shader
pub struct FloatData(pub f32);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FloatMetadata {
    pub default: f32,
    pub min: f32,
    pub max: f32,
    pub steps: Option<f32>, // E.g. to force to increment 1 by 1 to emulate an int, or force a kernel size to be odd

                            // display_precision: f32 // to allow some vars to have very precise decimals
                            // has_min: bool,
                            // has_max: bool,
                            // is_slider: bool,
                            // is_logarithmic: bool,
}

impl Default for FloatMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: 0.0,
            max: 1.0,
            steps: None,
        }
    }
}

#[typetag::serde]
impl VariableContent for Float {
    fn debug(&self) -> String {
        format!("Float: {}", self.data.0)
    }

    fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.data.0)
    }

    fn glsl_type_as_string(&self) -> &'static str {
        "float"
    }

    fn eval_uniform_in_glsl(&self, name: &str) -> String {
        name.to_string()
    }
}
