use utils::ImageSize;

/// Tolerance thresholds for snapshot comparisons. Both default to 0 so local
/// runs stay strict; CI passes non-zero values to absorb lavapipe / cross-GPU
/// noise. A pixel "differs" only when its max channel diff exceeds
/// `max_channel_diff`. A comparison "passes" when the fraction of differing
/// pixels is at most `max_pixel_diff_fraction`.
#[derive(Clone, Copy)]
pub struct ComparisonTolerance {
    pub max_channel_diff: u8,
    pub max_pixel_diff_fraction: f64,
}

impl ComparisonTolerance {
    pub const STRICT: Self = Self {
        max_channel_diff: 0,
        max_pixel_diff_fraction: 0.0,
    };
}

/// Result of comparing two images pixel-by-pixel.
pub struct ComparisonResult {
    pub passed: bool,
    pub different_pixels: u32,
    pub total_pixels: u32,
    pub max_channel_difference: u8,
}

impl std::fmt::Display for ComparisonResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.passed {
            write!(f, "PASSED")
        } else {
            write!(
                f,
                "FAILED: {}/{} pixels differ (max channel diff: {})",
                self.different_pixels, self.total_pixels, self.max_channel_difference
            )
        }
    }
}

/// Compare two RGBA8 pixel buffers. With strict tolerance (the default), any
/// difference is a failure - that's the local-dev gate. CI passes a non-strict
/// tolerance to absorb the noise floor of software-rendered Vulkan (lavapipe).
// TODO(Tests) improve comparison by using Lab, or even better use an official smart method
pub fn compare_pixels(
    actual: &[u8],
    reference: &[u8],
    size: ImageSize,
    tolerance: ComparisonTolerance,
) -> ComparisonResult {
    let total_pixels = size.pixels_count() as u32;

    assert_eq!(
        actual.len(),
        reference.len(),
        "Actual and reference images have different sizes ({} vs {} bytes). \
         Did the render size change? Regenerate references with --update-references.",
        actual.len(),
        reference.len()
    );

    let mut different_pixels = 0u32;
    let mut max_channel_difference = 0u8;

    for (actual_pixel, reference_pixel) in actual.chunks(4).zip(reference.chunks(4)) {
        let mut pixel_max_diff = 0u8;
        for channel in 0..4 {
            let diff = actual_pixel[channel].abs_diff(reference_pixel[channel]);
            pixel_max_diff = pixel_max_diff.max(diff);
        }
        max_channel_difference = max_channel_difference.max(pixel_max_diff);
        if pixel_max_diff > tolerance.max_channel_diff {
            different_pixels += 1;
        }
    }

    let differing_fraction = f64::from(different_pixels) / f64::from(total_pixels.max(1));
    let passed = differing_fraction <= tolerance.max_pixel_diff_fraction;

    ComparisonResult {
        passed,
        different_pixels,
        total_pixels,
        max_channel_difference,
    }
}
