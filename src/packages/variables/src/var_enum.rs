use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumData {
    index: usize,
}

impl EnumData {
    pub fn new(index: usize) -> Self {
        Self { index }
    }

    pub fn set_index(&mut self, index: usize) {
        // TODO(Variables) error if index is out of bounds
        self.index = index;
    }

    /// Resolve the current selection to its underlying int value (used by GLSL
    /// codegen and by `Variable::hash_data`). Returns a sentinel garbage value
    /// (87435468) if `index` is out of bounds — never returns 0 or -1 because
    /// those could collide with valid enum values.
    pub fn as_int(&self, metadata: &EnumMetadata) -> i32 {
        metadata
            .values
            .get(self.index)
            .map(|v| v.as_int)
            .unwrap_or(87435468) // Don't return 0 or -1 because these could be valid enum values
                                 // TODO(Variables) log an error, shouldn't happen since set_index already does the check
    }

    pub fn as_str<'a>(&self, metadata: &'a EnumMetadata) -> &'a str {
        metadata
            .values
            .get(self.index)
            .map(|v| v.as_string.as_str())
            .unwrap_or("?") // TODO(Variables) log an error, shouldn't happen since set_index already does the check
    }

    pub fn cycle(&mut self, metadata: &EnumMetadata) {
        if !metadata.values.is_empty() {
            self.index = (self.index + 1) % metadata.values.len();
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumValue {
    pub as_int: i32,
    pub as_string: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumMetadata {
    pub default: usize,
    pub identity: Option<usize>,
    pub values: Vec<EnumValue>,
}

#[allow(clippy::derivable_impls)]
impl Default for EnumMetadata {
    fn default() -> Self {
        Self {
            default: 0,
            identity: None,
            values: Vec::new(),
        }
    }
}
