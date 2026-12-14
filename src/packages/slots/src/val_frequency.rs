use serde::{Deserialize, Serialize};

/// In hertz.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct FrequencyValue(pub f64);

/// The lowest and the highest frequency of the band `width_in_octaves` wide around
/// `center_in_hertz`, on a logarithmic axis: a width means the same interval at any center. A
/// negative width reads as its opposite.
pub fn band_span_in_hertz(center_in_hertz: f64, width_in_octaves: f64) -> (f64, f64) {
    let half_width = 2f64.powf(width_in_octaves.abs() / 2.0);
    (center_in_hertz / half_width, center_in_hertz * half_width)
}

/// The center in hertz and the width in octaves of the band from `low_in_hertz` to
/// `high_in_hertz`: [`band_span_in_hertz`]'s inverse.
pub fn band_center_and_width(low_in_hertz: f64, high_in_hertz: f64) -> (f64, f64) {
    (
        (low_in_hertz * high_in_hertz).sqrt(),
        (high_in_hertz / low_in_hertz).log2(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A band of 20 Hz-20 kHz is centered near 632 Hz, about 10 octaves wide, and back.
    #[test]
    fn a_bands_span_and_its_center_and_width_give_each_other() {
        let (center, width) = band_center_and_width(20.0, 20_000.0);
        assert!((center - 632.46).abs() < 0.01);
        assert!((width - 9.966).abs() < 0.001);
        let (low, high) = band_span_in_hertz(center, width);
        assert!((low - 20.0).abs() < 1e-9 && (high - 20_000.0).abs() < 1e-6);
        assert_eq!(band_span_in_hertz(center, -width), (low, high));
    }
}
