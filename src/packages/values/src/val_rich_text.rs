use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub enum FontUnit {
    #[default]
    Px,
    Vh,
    Em,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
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

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct RichTextValue(pub Vec<RichChar>);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct RichTextMetadata {
    pub is_multiline: bool,
}

impl RichTextMetadata {
    pub fn default_value(&self) -> RichTextValue {
        RichTextValue::default()
    }
}
