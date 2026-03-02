use super::variable::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Enum {
    pub data: EnumData,
    pub metadata: EnumMetadata,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
/// Index into the `possible_values` array in EnumMetadata
pub struct EnumData(pub usize);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumPossibleValue {
    pub as_int: i32,
    pub as_string: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumMetadata {
    pub default: usize,
    pub identity: Option<usize>,
    pub possible_values: Vec<EnumPossibleValue>,
}

impl Default for EnumMetadata {
    fn default() -> Self {
        Self {
            default: 0,
            identity: None,
            possible_values: vec![EnumPossibleValue {
                as_int: 0,
                as_string: "Default Value".into(),
            }],
        }
    }
}

#[typetag::serde]
impl VariableContent for Enum {
    fn as_bytes(&self) -> &[u8] {
        if self.data.0 >= self.metadata.possible_values.len() {
            // TODO log an error
            return bytemuck::bytes_of(&0_i32);
        }
        bytemuck::bytes_of(&self.metadata.possible_values[self.data.0].as_int)
    }

    fn glsl_type_as_string(&self) -> &'static str {
        "int"
    }

    fn eval_uniform_in_glsl(&self, name: &str) -> String {
        name.to_string()
    }

    fn as_f64(&self) -> Option<f64> {
        if self.data.0 >= self.metadata.possible_values.len() {
            // TODO log an error?
            return Some(-1.0);
        }
        Some(self.metadata.possible_values[self.data.0].as_int as f64)
    }
}
