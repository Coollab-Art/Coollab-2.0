use crate::EnumValueBridge;
use serde::{Deserialize, Serialize};

/// What a font size / spacing / width number is measured in: pixels, percent of
/// the canvas height, or multiples of the character's own font size.
///
/// An `Enum` value rather than a string, so a graph cannot carry an unrecognized
/// unit at all. The matching `DtyFontUnit` pin marker is hand-written in
/// `runtime` instead of derived here: `EnumDataType` emits `::runtime::` paths,
/// and `slots` cannot depend on `runtime`.
#[derive(
    Serialize,
    Deserialize,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Default,
    EnumValueBridge,
    schemars::JsonSchema,
)]
pub enum FontUnit {
    #[default]
    Px,
    Vh,
    Em,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, schemars::JsonSchema)]
pub struct RichChar {
    pub character: char,
    pub bold: bool,
    pub italic: bool,
    pub font_size: f32,
    pub font_unit: FontUnit,
    pub color: [f32; 4],
    pub translation: [f32; 2],
    pub scale: [f32; 2],
    pub rotation: f32,
}

impl Default for RichChar {
    fn default() -> Self {
        Self {
            character: ' ',
            bold: false,
            italic: false,
            font_size: 48.0,
            font_unit: FontUnit::Px,
            color: [1.0, 1.0, 1.0, 1.0],
            translation: [0.0, 0.0],
            scale: [1.0, 1.0],
            rotation: 0.0,
        }
    }
}

/// One entry per character, not per styled range - see
/// `165-RichText and Per-Character Animation.md`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default, schemars::JsonSchema)]
pub struct RichTextValue(pub Vec<RichChar>);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default, schemars::JsonSchema)]
pub struct RichTextMetadata {
    /// Unread until the styled-text widget exists - it is what will tell that
    /// widget to be a text area rather than a single line. Not dead code.
    pub is_multiline: bool,
}

impl RichTextMetadata {
    pub fn default_value(&self) -> RichTextValue {
        RichTextValue::default()
    }
}
