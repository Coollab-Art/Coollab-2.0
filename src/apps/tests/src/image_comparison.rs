use utils::ImageSize;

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

/// Compare two RGBA8 pixel buffers pixel-by-pixel.
/// Currently pixel-perfect: any difference is a failure.
// TODO(Tests): add configurable per-pixel threshold and total-different-pixels threshold for cross-GPU tolerance and other invisible variations
// TODO(Tests) improve comparison by using Lab, or even better use an official smart method
pub fn compare_pixels(actual: &[u8], reference: &[u8], size: ImageSize) -> ComparisonResult {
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
        let mut pixel_differs = false;
        for channel in 0..4 {
            let diff = actual_pixel[channel].abs_diff(reference_pixel[channel]);
            if diff > 0 {
                pixel_differs = true;
                max_channel_difference = max_channel_difference.max(diff);
            }
        }
        if pixel_differs {
            different_pixels += 1;
        }
    }

    ComparisonResult {
        passed: different_pixels == 0,
        different_pixels,
        total_pixels,
        max_channel_difference,
    }
}
