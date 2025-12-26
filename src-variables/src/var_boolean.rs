use super::*;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Boolean {
    pub data: BooleanData,
    pub metadata: BooleanMetadata,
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
pub struct BooleanData(
    #[serde(with = "bool_u32")] pub u32, // HACK should be bool but to copy data to uniform buffer u32 is easier
);
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BooleanMetadata {
    pub default: bool,
}

#[typetag::serde]
impl VariableContent for Boolean {
    fn debug(&self) -> String {
        format!("Boolean: {}", self.data.0)
    }

    fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.data.0)
    }

    fn glsl_type_as_string(&self) -> &'static str {
        "uint"
    }

    fn eval_uniform_in_glsl(&self, name: &str) -> String {
        format!("{} != 0u", name)
    }
}
