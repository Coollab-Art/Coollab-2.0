use crate::operations::input_pin::InputPin;
use crate::operations::interpolation_filter::{DtyInterpolationFilter, InterpolationFilter};
use runtime_derive::{EnumDataType, InputPins};
use utils::Rect;
use values::EnumValueBridge;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResizeBehaviour {
    pub placement: ResizePlacement,
    pub filter: InterpolationFilter,
}

#[derive(Clone, Debug, Hash, InputPins)]
pub struct ResizeBehaviourPins {
    pub placement: InputPin<DtyResizePlacement>,
    pub filter: InputPin<DtyInterpolationFilter>,
}

/// How the source image is placed within the target area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumValueBridge, EnumDataType)]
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
