use crate::{AlphaEncoding, Encoding, FloatWidth, RadianceUnit};
use serde::{Deserialize, Serialize};

/// `Radiance`, linear with straight alpha, in `RadianceValue::ENCODING`: 1 is the
/// reference white.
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
pub struct RadianceValue {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RadianceValue {
    pub const BLACK: Self = Self::new(0., 0., 0., 1.);
    /// How every `Radiance` value holds it.
    pub const ENCODING: Encoding = Encoding::Radiance {
        width: FloatWidth::F32,
        unit: RadianceUnit::Relative,
        alpha: AlphaEncoding::Straight,
    };

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn channels(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}
