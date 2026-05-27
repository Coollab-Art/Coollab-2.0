use image::RgbaImage;

/// Tolerance for snapshot comparisons. `min_ssim` is the lowest SSIM score the
/// comparison will accept as a pass; defaults to 1.0 (strict, every pixel must
/// match exactly) so local runs catch any regression. CI passes a smaller
/// value (e.g. 0.97) to absorb the sub-perceptual drift between dev GPUs and
/// software-rendered Vulkan (lavapipe).
///
/// SSIM was chosen over naive max-channel-diff / pixel-fraction tolerances
/// because shaders like blur, bloom, and feedback effects produce images where
/// nearly every pixel is off by a small amount (sub-pixel rounding cascading
/// through the shader). Those are visually identical but fail any naive
/// per-pixel cap. SSIM scores them correctly because it measures local
/// structural similarity rather than global pixel equality.
#[derive(Clone, Copy)]
pub struct ComparisonTolerance {
    pub min_ssim: f64,
}

impl ComparisonTolerance {
    pub const STRICT: Self = Self { min_ssim: 1.0 };
}

/// Result of comparing two images.
pub struct ComparisonResult {
    pub passed: bool,
    pub ssim: f64,
}

impl std::fmt::Display for ComparisonResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = if self.passed { "PASSED" } else { "FAILED" };
        write!(f, "{status} (SSIM {:.3})", self.ssim)
    }
}

/// Compare two RGBA8 images via per-channel SSIM, averaged across R/G/B/A.
/// Returns the mean SSIM and whether it meets the tolerance's `min_ssim`.
pub fn compare_images(
    actual: &RgbaImage,
    reference: &RgbaImage,
    tolerance: ComparisonTolerance,
) -> ComparisonResult {
    assert_eq!(
        actual.dimensions(),
        reference.dimensions(),
        "Actual and reference images have different sizes ({:?} vs {:?}). \
         Did the render size change? Regenerate references with --update-refs.",
        actual.dimensions(),
        reference.dimensions()
    );

    let ssim = mean_ssim_rgba(actual, reference);
    ComparisonResult {
        passed: ssim >= tolerance.min_ssim,
        ssim,
    }
}

/// Mean SSIM over the four RGBA channels treated as grayscale planes. Using
/// `image-compare`'s grayscale SSIM per channel keeps the implementation
/// straightforward and gives every channel equal weight, including alpha.
fn mean_ssim_rgba(actual: &RgbaImage, reference: &RgbaImage) -> f64 {
    let mut sum = 0.0;
    for channel in 0..4 {
        let actual_plane = extract_channel(actual, channel);
        let reference_plane = extract_channel(reference, channel);
        let result = image_compare::gray_similarity_structure(
            &image_compare::Algorithm::MSSIMSimple,
            &actual_plane,
            &reference_plane,
        )
        .expect("gray_similarity_structure on equal-sized planes never fails");
        sum += result.score;
    }
    sum / 4.0
}

// We have to deinterleave each channel into its own contiguous buffer because
// `image-compare`'s gray SSIM needs `&GrayImage` and there's no strided-view
// path - a single RGBA channel is stride-4 in memory, not contiguous.
// `dssim-core` would let us skip the copy and uses multi-scale SSIM (more
// accurate) but is AGPL-3.0, which would force the whole project under copyleft.
// See `77-CI Tests and Release Builds.md` for the full library-choice rationale.
fn extract_channel(image: &RgbaImage, channel_index: usize) -> image::GrayImage {
    let (width, height) = image.dimensions();
    let mut plane = image::GrayImage::new(width, height);
    for (src, dst) in image.pixels().zip(plane.pixels_mut()) {
        dst.0[0] = src.0[channel_index];
    }
    plane
}
