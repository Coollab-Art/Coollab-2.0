use serde::{Deserialize, Serialize};
use utils::ImageSize;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, schemars::JsonSchema)]
pub struct ImageSizeValue(#[schemars(with = "ImageSizeSchema")] pub ImageSize);

/// `ImageSize`'s JSON form, for the schema: `utils` has no `schemars`.
#[derive(schemars::JsonSchema)]
#[schemars(rename = "ImageSize")]
#[expect(
    dead_code,
    reason = "read by the `JsonSchema` derive only; nothing builds one"
)]
struct ImageSizeSchema {
    /// At least 1.
    width: u32,
    /// At least 1.
    height: u32,
}
