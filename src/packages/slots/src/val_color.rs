use crate::{AlphaEncoding, ColorSpace, Encoding, FloatWidth};
use serde::{Deserialize, Serialize};

/// A colour as a picker shows it, in `ColorValue::ENCODING`.
#[derive(
    Serialize,
    Deserialize,
    Clone,
    Copy,
    Debug,
    PartialEq,
    bytemuck::Pod,
    bytemuck::Zeroable,
    schemars::JsonSchema,
)]
#[repr(C)]
pub struct ColorValue {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32, // TODO(Values) store as uint8 instead? Since we are gonna send them to the UI anyways which expects 8bit per channel (at least for the default color input)
}

impl ColorValue {
    pub const TRANSPARENT: Self = Self::new(0., 0., 0., 0.);
    pub const BLACK: Self = Self::new(0., 0., 0., 1.);
    /// How every colour value holds its colour: there is no conversion of a
    /// value yet, so this is the one a slot reading a colour value accepts.
    pub const ENCODING: Encoding = Encoding::Color {
        width: FloatWidth::F32,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    };

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct ColorMetadata {
    pub default: ColorValue,
    pub identity: Option<ColorValue>,
}

impl ColorMetadata {
    pub fn default_value(&self) -> ColorValue {
        self.default
    }
}

impl Default for ColorMetadata {
    fn default() -> Self {
        Self {
            default: ColorValue::BLACK,
            identity: None,
        }
    }
}
