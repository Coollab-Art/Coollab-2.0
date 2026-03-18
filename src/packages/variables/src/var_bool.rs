use super::variable::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Bool {
    pub data: BoolData,
    pub metadata: BoolMetadata,
}

mod bool_u32 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(value: &u32, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_bool(*value != 0)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<u32, D::Error>
    where
        D: Deserializer<'de>,
    {
        let b = bool::deserialize(deserializer)?;
        Ok(b as u32)
    }
}

#[repr(C)] // Needed to send the data to the shader
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BoolData(
    #[serde(with = "bool_u32")] pub u32, // HACK should be bool but to copy data to uniform buffer u32 is easier
);
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BoolMetadata {
    pub default: bool,
    pub identity: Option<bool>,
}

#[allow(clippy::derivable_impls)]
impl Default for BoolMetadata {
    fn default() -> Self {
        Self {
            default: false,
            identity: None,
        }
    }
}

#[typetag::serde]
impl VariableContent for Bool {
    fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.data.0) // TODO should store bool and only convert to u32 here. We can reuse the scratch buffer approach to inject the right bytes into the given buffer instead of returning a reference
    }

    fn glsl_type(&self) -> &'static str {
        "bool"
    }

    fn glsl_type_in_ubo(&self) -> &'static str {
        "uint"
    }

    fn is_bool(&self) -> bool {
        true
    }

    fn as_f64(&self) -> Option<f64> {
        Some(self.data.0 as f64)
    }
}
