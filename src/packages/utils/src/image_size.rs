use crate::user_error;
use crate::{Error, Result};

/// Pass this around instead of separate `width: u32, height: u32` arguments.
///
/// `u32` because that is what every image API - GPU texture and CPU buffer
/// alike - is indexed by, so the upper bound needs no checking. The only thing
/// [`new`](Self::new) verifies is that neither side is zero. The device's
/// `max_texture_dimension_2d` is *not* checked here: that is a capability,
/// known only at texture creation, where the runtime's pool checks it.
///
/// `#[repr(C)]` and `bytemuck::Pod` so it can be hashed as raw bytes.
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
// Through `new`, so a deserialized size holds the same promise as a built one.
#[serde(try_from = "UncheckedImageSize")]
#[repr(C)]
pub struct ImageSize {
    width: u32,
    height: u32,
}

impl ImageSize {
    /// A zero-sized image is meaningless. Public so a pin's `min` metadata can
    /// state the same bound rather than restating the number.
    pub const MIN_DIMENSION: u32 = 1;

    /// Public for the same reason as [`MIN_DIMENSION`](Self::MIN_DIMENSION);
    /// `new` doesn't check it, since the field type already does.
    pub const MAX_DIMENSION: u32 = u32::MAX;

    /// The fallback size for anything that needs a concrete one before the user
    /// picks it. A `const`, so it needs neither [`new`](Self::new)'s `Result` nor
    /// [`new_clamped`](Self::new_clamped)'s never-taken clamp.
    pub const FULL_HD: Self = Self {
        width: 1920,
        height: 1080,
    };

    pub const ONE_PIXEL: Self = Self {
        width: 1,
        height: 1,
    };

    pub fn new(width: u32, height: u32) -> Result<Self> {
        let verify = |name: &str, value: u32| -> Result<()> {
            if value < Self::MIN_DIMENSION {
                return Err(user_error!("image {name} must not be zero"));
            }
            Ok(())
        };
        verify("width", width)?;
        verify("height", height)?;
        Ok(Self { width, height })
    }

    /// Raises a zero to [`MIN_DIMENSION`](Self::MIN_DIMENSION) instead of
    /// erroring. For sizes coming from a window, surface or texture, where a
    /// zero is a transient platform state (a minimized window) rather than a
    /// caller mistake. Use [`new`](Self::new) for anything derived from user data.
    pub fn new_clamped(width: u32, height: u32) -> Self {
        Self {
            width: width.max(Self::MIN_DIMENSION),
            height: height.max(Self::MIN_DIMENSION),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// `u64` because the widest allowed image squared overflows a `u32` -
    /// multiplying in the field type would panic in debug.
    pub fn pixels_count(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn aspect_ratio_f32(&self) -> f32 {
        self.width as f32 / self.height as f32
    }

    pub fn aspect_ratio_f64(&self) -> f64 {
        f64::from(self.width) / f64::from(self.height)
    }
}

#[derive(serde::Deserialize)]
struct UncheckedImageSize {
    width: u32,
    height: u32,
}

impl TryFrom<UncheckedImageSize> for ImageSize {
    type Error = Error;

    fn try_from(size: UncheckedImageSize) -> Result<Self> {
        Self::new(size.width, size.height)
    }
}

impl TryFrom<(u32, u32)> for ImageSize {
    type Error = Error;

    fn try_from((width, height): (u32, u32)) -> Result<Self> {
        Self::new(width, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zero_dimension_is_rejected() {
        assert!(ImageSize::new(0, 16).is_err());
        assert!(ImageSize::new(16, 0).is_err());
        assert!(ImageSize::new(1, 1).is_ok());
    }

    /// Guards the `u64::from` widening: multiplying in `u32` overflows at the
    /// widest representable size, which panics in debug.
    #[test]
    fn pixels_count_does_not_overflow_at_the_widest_size() {
        let widest = ImageSize::new(u32::MAX, u32::MAX).unwrap();
        assert_eq!(
            widest.pixels_count(),
            u64::from(u32::MAX) * u64::from(u32::MAX)
        );
    }

    #[test]
    fn new_clamped_raises_a_zero_dimension() {
        let size = ImageSize::new_clamped(0, 0);
        assert_eq!(size.width(), ImageSize::MIN_DIMENSION);
        assert_eq!(size.height(), ImageSize::MIN_DIMENSION);
    }
}
