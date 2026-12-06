use crate::{AlphaEncoding, ColorRange, ColorSpace, ColorStorage, Encoding, FloatWidth};
use serde::{Deserialize, Serialize};

/// A `Color` as a picker shows it, in `ColorValue::ENCODING`: it may
/// overshoot, typed past 1.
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
    pub const WHITE: Self = Self::new(1., 1., 1., 1.);
    /// How every colour value holds its colour: there is no conversion of a
    /// value yet, so this is the one a slot reading a colour value accepts.
    pub const ENCODING: Encoding = Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    };

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn channels(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}
