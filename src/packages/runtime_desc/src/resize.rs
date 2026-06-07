use crate::source::Source;
use utils::{ImageSize, Rect};

/// The resolved placement+filter the runtime hands to the resize itself, after
/// reading any Variable-bound `ResizeBehaviourDesc` fields off the blackboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResizeBehaviour {
    pub placement: ResizePlacement,
    pub filter: ResizeFilter,
}

/// The desc form of `ResizeBehaviour`: each field may be hardcoded or driven by
/// a Blackboard Variable. The runtime resolves it to a `ResizeBehaviour` per frame.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ResizeBehaviourDesc {
    pub placement: Source<ResizePlacement>,
    pub filter: Source<ResizeFilter>,
}

/// What size a `ResizeImage` node resizes to. `RenderSize` reads the ambient
/// per-frame render size (a parameter of `Runtime::render`, not a Variable);
/// `Fixed` pins a chosen resolution. See `81-Render Size at the Output Boundary.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResizeTarget {
    Fixed(ImageSize),
    RenderSize,
}

/// How the source image is placed within the target area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, variables::EnumVariableBridge)]
pub enum ResizePlacement {
    /// Scales the image to fit entirely within the target while preserving the original aspect ratio (like CSS `object-fit: contain`).
    Fit,
    /// Scales the image so its width matches the target width; height is scaled proportionally (may overflow vertically).
    FitX,
    /// Scales the image so its height matches the target height; width is scaled proportionally (may overflow horizontally).
    FitY,
    /// Stretches the image to exactly fill the target, ignoring the original aspect ratio.
    Stretch,
}

impl ResizePlacement {
    /// Where a source image of the given aspect ratio lands when placed inside `destination_area`.
    pub fn destination_rect(
        self,
        source_aspect_ratio: f32,
        destination_area: Rect<f32>,
    ) -> Rect<f32> {
        let (width, height) = match self {
            ResizePlacement::Fit => {
                let scale = (destination_area.w / source_aspect_ratio).min(destination_area.h);
                (source_aspect_ratio * scale, scale)
            }
            ResizePlacement::FitX => (destination_area.w, destination_area.w / source_aspect_ratio),
            ResizePlacement::FitY => (source_aspect_ratio * destination_area.h, destination_area.h),
            ResizePlacement::Stretch => (destination_area.w, destination_area.h),
        };
        // Center the scaled source within the destination area (overflow stays centered too).
        Rect {
            x: destination_area.x + (destination_area.w - width) / 2.,
            y: destination_area.y + (destination_area.h - height) / 2.,
            w: width,
            h: height,
        }
    }
}

/// Interpolation filter used when resizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, variables::EnumVariableBridge)]
pub enum ResizeFilter {
    /// Bilinear interpolation; smooth result. Good for photographic content and general use.
    Linear,
    /// No interpolation; picks the nearest pixel. Good for pixel art or when exact pixel values matter.
    Nearest,
}
