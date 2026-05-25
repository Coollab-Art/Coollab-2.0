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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_meta(values: &[(i32, &str)]) -> EnumMetadata {
        EnumMetadata {
            default: 0,
            identity: None,
            values: values
                .iter()
                .map(|(as_int, as_string)| EnumValue {
                    as_int: *as_int,
                    as_string: (*as_string).to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn as_int_returns_value_at_index() {
        let meta = make_meta(&[(10, "ten"), (20, "twenty"), (30, "thirty")]);
        assert_eq!(EnumData::new(0).as_int(&meta), 10);
        assert_eq!(EnumData::new(1).as_int(&meta), 20);
        assert_eq!(EnumData::new(2).as_int(&meta), 30);
    }

    #[test]
    fn as_int_out_of_bounds_avoids_valid_enum_values() {
        // Contract (per doc on as_int): the sentinel must not be 0 or -1,
        // since those are common valid enum int values that would silently
        // collide. The exact sentinel number is an implementation detail.
        let meta = make_meta(&[(0, "zero")]);
        let value = EnumData::new(5).as_int(&meta);
        assert_ne!(value, 0);
        assert_ne!(value, -1);
    }

    #[test]
    fn cycle_wraps_around() {
        let meta = make_meta(&[(0, "a"), (1, "b"), (2, "c")]);
        let mut data = EnumData::new(0);
        data.cycle(&meta);
        assert_eq!(data.as_str(&meta), "b");
        data.cycle(&meta);
        assert_eq!(data.as_str(&meta), "c");
        data.cycle(&meta);
        assert_eq!(data.as_str(&meta), "a");
    }

    #[test]
    fn cycle_on_empty_metadata_does_not_panic() {
        let meta = EnumMetadata::default();
        let mut data = EnumData::new(0);
        data.cycle(&meta); // Would panic on `% 0` if guard was missing.
    }
}
