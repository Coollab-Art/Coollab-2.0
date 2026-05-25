/// Width/height pair in pixels. Used everywhere a 2D size is needed: textures,
/// render targets, viewports, image data. Pass this around instead of separate
/// `width: u32, height: u32` arguments. `#[repr(C)]` and `bytemuck::Pod` so it
/// can be uploaded directly to GPU uniforms.
// TODO(Utils) ensure that width and height are >= 1?
#[derive(
    Clone,
    Copy,
    Debug,
    Hash,
    PartialEq,
    Eq,
    bytemuck::Pod,
    bytemuck::Zeroable,
    serde::Serialize,
    serde::Deserialize,
)]
#[repr(C)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}

impl ImageSize {
    pub fn pixels_count(&self) -> usize {
        self.width as usize * self.height as usize
    }

    pub fn aspect_ratio(&self) -> f32 {
        self.width as f32 / self.height as f32
    }
}

impl From<(u32, u32)> for ImageSize {
    fn from((width, height): (u32, u32)) -> Self {
        Self { width, height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guards the `as usize` widening: if someone "simplifies" the impl to
    /// `(self.width * self.height) as usize`, the multiply happens in u32 and
    /// overflows (panics in debug, wraps in release).
    #[test]
    fn pixels_count_widens_before_multiplying() {
        let size = ImageSize {
            width: 65535,
            height: 65535,
        };
        assert_eq!(size.pixels_count(), 65535usize * 65535usize);
    }
}
