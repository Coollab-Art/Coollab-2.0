use super::variable::*;
use serde::{Deserialize, Serialize};

// TODO create our own VARIABLE macro that does some of the boilerplate?
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Int {
    pub data: IntData,
    pub metadata: IntMetadata,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[repr(C)] // Needed to send the data to the shader
pub struct IntData(pub i32);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct IntMetadata {
    pub default: i32,
    pub min: i32,
    pub max: i32,
    pub steps: Option<i32>, // E.g. to force to increment 1 by 1 to emulate an int, or force a kernel size to be odd

                            // has_min: bool,
                            // has_max: bool,
                            // is_slider: bool,
                            // is_logarithmic: bool,
}

impl Default for IntMetadata {
    fn default() -> Self {
        Self {
            default: 0,
            min: 0,
            max: 10,
            steps: None,
        }
    }
}

#[typetag::serde]
impl VariableContent for Int {
    fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.data.0)
    }

    fn glsl_type_as_string(&self) -> &'static str {
        "int"
    }

    fn eval_uniform_in_glsl(&self, name: &str) -> String {
        name.to_string()
    }

    fn as_f64(&self) -> Option<f64> {
        Some(self.data.0 as f64)
    }
}
