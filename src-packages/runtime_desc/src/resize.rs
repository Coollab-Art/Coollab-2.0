#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResizeBehaviour {
    pub placement: ResizePlacement,
    pub filter: ResizeFilter,
}

/// How the source image is placed within the target area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResizePlacement {
    /// Scales the image to fit entirely within the target while preserving the original aspect ratio (like CSS `object-fit: contain`). Unused areas are transparent.
    Fit,
    /// Scales the image so its width matches the target width; height is scaled proportionally (may overflow vertically). Unused areas are transparent.
    FitX,
    /// Scales the image so its height matches the target height; width is scaled proportionally (may overflow horizontally). Unused areas are transparent.
    FitY,
    /// Stretches the image to exactly fill the target, ignoring the original aspect ratio.
    Stretch,
}

/// Interpolation filter used when resizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResizeFilter {
    /// Bilinear interpolation; smooth result. Good for photographic content and general use.
    Linear,
    /// No interpolation; picks the nearest pixel. Good for pixel art or when exact pixel values matter.
    Nearest,
}
