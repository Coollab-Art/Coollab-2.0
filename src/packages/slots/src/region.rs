//! What part of the scene frame a function is read over, how far from the point it is evaluated
//! at an input of it is read, and what an image is outside the part it spans. See
//! `frame.rs` for the frame itself, `328-Regions.md` for the decisions.

use crate::EnumValueBridge;
use glam::DVec2;
use serde::{Deserialize, Serialize};

/// A rectangle of the scene frame, in its units: what a bake covers, and the part of the frame an
/// image spans.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Region2D {
    pub min: DVec2,
    pub max: DVec2,
}

impl Region2D {
    /// The frame of an image `size` large: its height spanning `[-1, 1]`, its width as its aspect
    /// makes it (`frame.rs`).
    pub fn frame_of(size: DVec2) -> Self {
        let half_width = size.x / size.y;
        Self {
            min: DVec2::new(-half_width, -1.),
            max: DVec2::new(half_width, 1.),
        }
    }

    /// The smallest region holding both.
    pub fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// Grown by `by` on every side; shrunk by a negative `by`, never past its centre.
    pub fn dilated(self, by: f64) -> Self {
        let centre = (self.min + self.max) / 2.;
        Self {
            min: (self.min - by).min(centre),
            max: (self.max + by).max(centre),
        }
    }

    /// Its width and height.
    pub fn extent(self) -> DVec2 {
        self.max - self.min
    }

    /// How many texels across and down it spans at `texels_per_unit`, at least one each way:
    /// rounded up, so a texel never stands for more than its share.
    pub fn texels_at(self, texels_per_unit: f64) -> (u64, u64) {
        // A frame's own extent is an exact count of texels, which rounding errors would push one
        // above.
        let texels = |extent: f64| {
            let texels = (extent * texels_per_unit - 1e-6).ceil();
            if texels.is_finite() && texels >= 1. {
                texels as u64
            } else {
                1
            }
        };
        let extent = self.extent();
        (texels(extent.x), texels(extent.y))
    }
}

/// How far from the point a function is evaluated at it reads one of its function inputs, which
/// decides the region a bake of what is wired there covers: declared per function input
/// (`DeclaredInput::bounds`), unless the code calls the input only at that point, which is
/// computed (`compiler`'s `calls_elsewhere`).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bounds {
    /// Only at the point it is evaluated at.
    Same,
    /// Anywhere within this distance of it, in the scene frame's units: an expression in a math
    /// expression's syntax over the single-value inputs of its function (`{reach}`), and
    /// `{footprint}`, the size of the area one evaluation stands for.
    Dilate(String),
    /// Anywhere: a read at a random point. A bake of what is wired there covers the frame only.
    Unbounded,
}

/// The name a [`Bounds::Dilate`] expression reads the footprint by, which is no input's.
pub const FOOTPRINT_PLACEHOLDER: &str = "footprint";

/// What an image is outside the part of the frame it spans: a property of its producer, never of
/// its reader, which cannot know whether it tiles.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, EnumValueBridge,
)]
pub enum Outside {
    /// Nothing: every scene renders onto a transparent background.
    #[default]
    Transparent,
    /// Its copies, each the mirror of its neighbours, so any image tiles seamlessly.
    Mirror,
    /// Its copies, edge to edge.
    Repeat,
    /// Its border, smeared outward.
    Clamp,
}

impl Outside {
    /// The number a shader reads it as: its option's (`EnumValueBridge::dropdown_options`).
    pub fn shader_index(self) -> i32 {
        match self {
            Outside::Transparent => 0,
            Outside::Mirror => 1,
            Outside::Repeat => 2,
            Outside::Clamp => 3,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(min: (f64, f64), max: (f64, f64)) -> Region2D {
        Region2D {
            min: DVec2::new(min.0, min.1),
            max: DVec2::new(max.0, max.1),
        }
    }

    #[test]
    fn a_frame_spans_its_aspect_across_and_two_down() {
        let frame = Region2D::frame_of(DVec2::new(1920., 1080.));
        assert_eq!(frame, region((-16. / 9., -1.), (16. / 9., 1.)));
    }

    #[test]
    fn a_union_holds_both_regions() {
        let left = region((-2., -1.), (0., 1.));
        let up = region((-1., 0.), (1., 3.));
        assert_eq!(left.union(up), region((-2., -1.), (1., 3.)));
        assert_eq!(left.union(left), left);
    }

    #[test]
    fn a_dilation_grows_every_side_and_shrinks_no_further_than_the_centre() {
        let square = region((-1., -1.), (1., 1.));
        assert_eq!(square.dilated(0.5), region((-1.5, -1.5), (1.5, 1.5)));
        assert_eq!(square.dilated(-0.5), region((-0.5, -0.5), (0.5, 0.5)));
        assert_eq!(square.dilated(-5.), region((0., 0.), (0., 0.)));
    }

    /// Two dilations in a row are one by their sum.
    #[test]
    fn dilations_compose_by_their_sum() {
        let frame = Region2D::frame_of(DVec2::new(4., 3.));
        let twice = frame.dilated(0.1).dilated(0.25);
        let once = frame.dilated(0.35);
        assert!(twice.min.abs_diff_eq(once.min, 1e-12));
        assert!(twice.max.abs_diff_eq(once.max, 1e-12));
    }

    /// At an image's own density, its frame is exactly its size, never a texel more.
    #[test]
    fn a_frame_at_its_own_density_is_its_size() {
        for (width, height) in [(1920., 1080.), (7., 3.), (1., 1000.)] {
            let size = DVec2::new(width, height);
            let texels = Region2D::frame_of(size).texels_at(height / 2.);
            assert_eq!(texels, (width as u64, height as u64));
        }
    }

    #[test]
    fn a_grown_region_takes_more_texels_and_an_empty_one_one() {
        let frame = Region2D::frame_of(DVec2::new(100., 100.));
        assert_eq!(frame.dilated(0.1).texels_at(50.), (110, 110));
        assert_eq!(frame.dilated(-2.).texels_at(50.), (1, 1));
    }

    #[test]
    fn bounds_are_written_as_a_brick_declares_them() {
        let read = |json: &str| serde_json::from_str::<Bounds>(json).unwrap();
        assert_eq!(read(r#""same""#), Bounds::Same);
        assert_eq!(read(r#""unbounded""#), Bounds::Unbounded);
        assert_eq!(
            read(r#"{"dilate": "{reach}"}"#),
            Bounds::Dilate("{reach}".to_owned())
        );
        assert!(serde_json::from_str::<Bounds>(r#""everywhere""#).is_err());
    }

    /// A shader numbers the options as the dropdown does.
    #[test]
    fn outside_is_numbered_in_a_shader_as_its_options_are() {
        for option in Outside::dropdown_options() {
            let outside = Outside::from_label(&option.as_string).unwrap();
            assert_eq!(i64::from(outside.shader_index()), option.as_int);
        }
    }
}
