use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumData {
    index: usize,
    values: Vec<EnumValue>,
}

impl EnumData {
    pub fn new(index: usize, values: Vec<EnumValue>) -> Self {
        Self { index, values }
    }

    pub fn as_int(&self) -> i32 {
        self.values
            .get(self.index)
            .map(|v| v.as_int)
            .unwrap_or(87435468) // Don't return 0 or -1 because these could be valid enum values
        // TODO log an error, shouldn't happen since set_index already does the check
    }

    pub fn as_str(&self) -> &str {
        self.values
            .get(self.index)
            .map(|v| v.as_string.as_str())
            .unwrap_or("?") // TODO log an error, shouldn't happen since set_index already does the check
    }

    pub fn values(&self) -> &[EnumValue] {
        &self.values
    }

    pub fn set_index(&mut self, index: usize) {
        // TODO error if index is out of bounds
        self.index = index;
    }

    pub fn cycle(&mut self) {
        if !self.values.is_empty() {
            self.index = (self.index + 1) % self.values.len();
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
}

#[allow(clippy::derivable_impls)]
impl Default for EnumMetadata {
    fn default() -> Self {
        Self {
            default: 0,
            identity: None,
        }
    }
}
