use serde::{Deserialize, Serialize};
use utils::ImageSize;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct ImageSizeValue(pub ImageSize);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ImageSizeMetadata {
    pub default: ImageSize,
}

impl ImageSizeMetadata {
    pub fn default_value(&self) -> ImageSizeValue {
        ImageSizeValue(self.default)
    }
}

#[allow(clippy::derivable_impls)] // Explicit default makes the intentional choice clear
impl Default for ImageSizeMetadata {
    fn default() -> Self {
        Self {
            default: ImageSize {
                width: 1920,
                height: 1080,
            },
        }
    }
}
