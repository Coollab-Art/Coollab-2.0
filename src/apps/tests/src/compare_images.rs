use image::RgbaImage;

/// Minimum SSIM a case must reach to pass, unless it sets its own `ssim` in its
/// sidecar JSON5. High by default because renders are expected to be
/// deterministic across platforms; a handful of tests loosen it per-case.
/// See `post-mortems/77-CI Tests and Release Builds.md`.
pub const DEFAULT_SSIM: f64 = 0.98;

pub struct ComparisonResult {
    pub passed: bool,
    pub ssim: f64,
}

/// Compare two RGBA8 images via per-channel SSIM, averaged across R/G/B/A.
/// Returns the mean SSIM and whether it meets `min_ssim`.
pub fn compare_images(
    actual: &RgbaImage,
    reference: &RgbaImage,
    min_ssim: f64,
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
        passed: ssim >= min_ssim,
        ssim,
    }
}

/// Mean SSIM over the four RGBA channels treated as grayscale planes - every
/// channel gets equal weight, including alpha.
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
