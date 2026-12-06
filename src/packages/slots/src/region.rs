//! What part of the scene frame a function is read over, and how far from the point it is
//! evaluated at an input of it is read. See `frame.rs` for the frame itself, `328-Regions.md` for
//! the decisions.

use glam::DVec2;
use serde::{Deserialize, Serialize};

/// A rectangle of the scene frame, in its units: what a bake covers, and the part of the frame an
/// image spans.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Region2D {
    /// Its bottom-left corner.
    pub min: DVec2,
    /// Its top-right corner.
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

/// How far from the point a function is evaluated at it reads one of its image inputs - a
/// function of one `Position2D` - which decides the region a bake of what is wired there covers:
/// declared per input (`DeclaredInput::bounds`), unless its code calls the input only at that
/// point, which is computed (`compiler`'s `calls_elsewhere`). A declaration is trusted: the
/// computation proves only what it can follow, so an author may vouch for a read it cannot prove
/// is at the point.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bounds {
    /// Only at the point it is evaluated at, as its author vouches: a read elsewhere then covers
    /// the visible frame only.
    #[serde(rename = "same")]
    AtThePoint,
    /// Anywhere within this distance of it, in the scene frame's units: an expression in a math
    /// expression's syntax over the inputs of its function holding one number - a Number, or what
    /// is one by a subtype (an Integer) - by their ids (`{your_input}`), and `{footprint}`, the
    /// size of the area one evaluation stands for.
    Dilate(String),
    /// Anywhere: a read at a random point. A bake of what is wired there covers the frame only.
    Unbounded,
}

/// The name a [`Bounds::Dilate`] expression reads the footprint by, which is no input's.
pub const FOOTPRINT_PLACEHOLDER: &str = "footprint";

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
        assert_eq!(read(r#""same""#), Bounds::AtThePoint);
        assert_eq!(read(r#""unbounded""#), Bounds::Unbounded);
        assert_eq!(
            read(r#"{"dilate": "{reach}"}"#),
            Bounds::Dilate("{reach}".to_owned())
        );
        assert!(serde_json::from_str::<Bounds>(r#""everywhere""#).is_err());
    }
}
