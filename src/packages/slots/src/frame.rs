//! The units and axes of every length, position, displacement and size, defined once;
//! `compiler::FRAME_WGSL` is its WGSL twin.
//!
//! - **2D, the scene frame**: origin at the image's centre, `y` up, `y = -1` at its bottom edge
//!   and `1` at its top edge, `x` in the same unit, so it spans `-width / height` to
//!   `width / height`: 1 is half the image's height, and a disk is round at any aspect. "The
//!   image" is the one being rendered: the render size of the scene placing it (a bake's target,
//!   the output, an export).
//! - **3D**: meters, right-handed, `Z` up - the 2D frame is the ground plane `z = 0` seen from
//!   above, `x` east and `y` north, and a 3D value seen in 2D drops its `z`.
//! - **Directions on the sphere** (an environment map, the skybox): equirectangular around `Z`.
//!
//! A pixel is addressed from the image's top-left corner, `y` down, its centre at half-integers
//! (`(i + 0.5, j + 0.5)` for the pixel of column `i`, row `j`), as a fragment's position is; a
//! texture's uv is a pixel's divided by the image's size. See `326-Units and Axes.md`.

use crate::Region2D;
use glam::{DVec2, DVec3};
use std::f64::consts::{PI, TAU};
use utils::{Clamped, ImageSize};

/// The point of the scene frame at `pixel` of an image `size` pixels large.
pub fn scene_from_pixel(pixel: DVec2, size: DVec2) -> DVec2 {
    DVec2::new(2. * pixel.x - size.x, size.y - 2. * pixel.y) / size.y
}

/// The pixel of an image `size` pixels large at `position`, a point of the scene frame: the
/// inverse of [`scene_from_pixel`].
pub fn pixel_from_scene(position: DVec2, size: DVec2) -> DVec2 {
    DVec2::new(position.x * size.y + size.x, size.y - position.y * size.y) / 2.
}

/// How many pixels a length of 1 in the scene frame spans in an image `size` pixels large.
pub fn pixels_per_scene_unit(size: DVec2) -> f64 {
    0.5 * size.y
}

/// The texture uv, from `(0, 0)` at the image's top-left corner to `(1, 1)` at its bottom-right,
/// of `position`, a point of the scene frame over an image `size` pixels large.
pub fn uv_from_scene(position: DVec2, size: DVec2) -> DVec2 {
    pixel_from_scene(position, size) / size
}

/// The point of the scene frame at the texture uv `uv` of an image `size` pixels large: the
/// inverse of [`uv_from_scene`].
pub fn scene_from_uv(uv: DVec2, size: DVec2) -> DVec2 {
    scene_from_pixel(uv * size, size)
}

/// The GL normalized coordinate, from `(0, 0)` at the image's bottom-left corner to `(1, 1)` at
/// its top-right - what foreign code (an ISF, a Shadertoy) shades a point at - of `position`, a
/// point of the scene frame over an image `size` pixels large.
pub fn gl_uv_from_scene(position: DVec2, size: DVec2) -> DVec2 {
    let uv = uv_from_scene(position, size);
    DVec2::new(uv.x, 1. - uv.y)
}

/// The point of the scene frame at the GL normalized coordinate `gl_uv` of an image `size` pixels
/// large: the inverse of [`gl_uv_from_scene`].
pub fn scene_from_gl_uv(gl_uv: DVec2, size: DVec2) -> DVec2 {
    scene_from_uv(DVec2::new(gl_uv.x, 1. - gl_uv.y), size)
}

/// The texture uv of `position`, a point of the scene frame, over an image spanning `region` of
/// it rather than the frame its size gives.
pub fn uv_from_scene_in_region(position: DVec2, region: Region2D) -> DVec2 {
    let Region2D { min, max } = region;
    DVec2::new(
        (position.x - min.x) / (max.x - min.x),
        (max.y - position.y) / (max.y - min.y),
    )
}

/// The point of the scene frame at the texture uv `uv` of an image spanning `region`: the inverse
/// of [`uv_from_scene_in_region`].
pub fn scene_from_uv_in_region(uv: DVec2, region: Region2D) -> DVec2 {
    let Region2D { min, max } = region;
    DVec2::new(
        min.x + uv.x * (max.x - min.x),
        max.y - uv.y * (max.y - min.y),
    )
}

/// The size of an image in pixels, as the frame's functions take it.
pub fn size_in_pixels(size: ImageSize) -> DVec2 {
    DVec2::new(size.width().into(), size.height().into())
}

/// The clip-space `xy` of `position`, a point of the scene frame over an image `size` pixels
/// large: `y` up, `-1` and `1` at the image's edges.
pub fn clip_from_scene(position: DVec2, size: DVec2) -> DVec2 {
    DVec2::new(position.x * size.y / size.x, position.y)
}

/// The clip-space `xy` at the texture uv `uv`: the same image, `y` flipped, `-1` to `1`.
pub fn clip_from_uv(uv: DVec2) -> DVec2 {
    DVec2::new(2. * uv.x - 1., 1. - 2. * uv.y)
}

/// The texture uv at the clip-space `xy` `clip`: the inverse of [`clip_from_uv`].
pub fn uv_from_clip(clip: DVec2) -> DVec2 {
    DVec2::new(0.5 * clip.x + 0.5, 0.5 - 0.5 * clip.y)
}

/// The texture uv of an equirectangular image `direction` looks at, `direction` not necessarily
/// normalized: `+z` the top row, `+x` the middle of the image, `+y` a quarter of the way across.
/// A `Y`-up environment map is seen where it was meant once its scene is turned `Z` up.
pub fn equirectangular_uv_from_direction(direction: DVec3) -> DVec2 {
    let direction = direction.normalize();
    DVec2::new(
        (-direction.y).atan2(direction.x) / TAU + 0.5,
        0.5 - direction.z.clamped(-1., 1.).asin() / PI,
    )
}

/// The unit direction an equirectangular image shows at the texture uv `uv`: the inverse of
/// [`equirectangular_uv_from_direction`].
pub fn direction_from_equirectangular_uv(uv: DVec2) -> DVec3 {
    let longitude = (uv.x - 0.5) * TAU;
    let latitude = (0.5 - uv.y) * PI;
    DVec3::new(
        latitude.cos() * longitude.cos(),
        -latitude.cos() * longitude.sin(),
        latitude.sin(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPSILON: f64 = 1e-12;

    fn assert_near(actual: DVec2, expected: DVec2) {
        assert!(
            actual.abs_diff_eq(expected, EPSILON),
            "{actual} instead of {expected}"
        );
    }

    /// A square image's corners are at `-1` and `1` on both axes, its centre at the origin, `y` up.
    #[test]
    fn a_square_image_spans_minus_one_to_one() {
        let size = DVec2::new(100., 100.);
        assert_near(scene_from_pixel(DVec2::ZERO, size), DVec2::new(-1., 1.));
        assert_near(scene_from_pixel(size, size), DVec2::new(1., -1.));
        assert_near(scene_from_pixel(size / 2., size), DVec2::ZERO);
        // The top-left pixel's centre.
        assert_near(
            scene_from_pixel(DVec2::splat(0.5), size),
            DVec2::new(-0.99, 0.99),
        );
    }

    /// A wide image keeps 1 as half its height: its `x` reaches `-width / height` and
    /// `width / height`.
    #[test]
    fn a_wide_image_keeps_its_height_as_the_unit() {
        let size = DVec2::new(200., 100.);
        assert_near(scene_from_pixel(DVec2::ZERO, size), DVec2::new(-2., 1.));
        assert_near(scene_from_pixel(size, size), DVec2::new(2., -1.));
        assert_near(scene_from_pixel(DVec2::new(100., 50.), size), DVec2::ZERO);
        // The bottom-right pixel's centre.
        assert_near(
            scene_from_pixel(DVec2::new(199.5, 99.5), size),
            DVec2::new(1.99, -0.99),
        );
    }

    #[test]
    fn pixel_from_scene_inverts_scene_from_pixel() {
        for size in [
            DVec2::new(100., 100.),
            DVec2::new(1920., 1080.),
            DVec2::new(3., 7.),
        ] {
            for pixel in [
                DVec2::ZERO,
                DVec2::new(0.5, 2.5),
                size,
                DVec2::new(-3., 12.),
            ] {
                assert_near(pixel_from_scene(scene_from_pixel(pixel, size), size), pixel);
            }
            let uv = DVec2::new(0.25, 0.75);
            assert_near(uv_from_scene(scene_from_uv(uv, size), size), uv);
        }
    }

    /// A texture's uv counts from its top-left corner, down: the scene's top-left corner is
    /// `(0, 0)`, its bottom-right `(1, 1)`.
    #[test]
    fn a_texture_uv_starts_at_the_top_left() {
        let size = DVec2::new(200., 100.);
        assert_near(uv_from_scene(DVec2::new(-2., 1.), size), DVec2::ZERO);
        assert_near(uv_from_scene(DVec2::new(2., -1.), size), DVec2::ONE);
        assert_near(uv_from_scene(DVec2::ZERO, size), DVec2::splat(0.5));
    }

    /// An image spanning the frame its size gives maps a point as an image of that size does.
    #[test]
    fn an_image_spanning_its_own_frame_maps_as_its_size_does() {
        let size = DVec2::new(200., 100.);
        let region = Region2D::frame_of(size);
        for position in [DVec2::new(0.3, -0.7), DVec2::new(-2.5, 1.2)] {
            assert_near(
                uv_from_scene_in_region(position, region),
                uv_from_scene(position, size),
            );
            let uv = uv_from_scene_in_region(position, region);
            assert_near(scene_from_uv_in_region(uv, region), position);
        }
    }

    /// Clip space and texture uv cover the same image, one `y` up from `-1`, the other `y` down
    /// from `0`; both agree with the scene frame.
    #[test]
    fn clip_space_and_texture_uv_cover_the_same_image() {
        let size = DVec2::new(200., 100.);
        assert_near(clip_from_uv(DVec2::ZERO), DVec2::new(-1., 1.));
        assert_near(clip_from_uv(DVec2::ONE), DVec2::new(1., -1.));
        for uv in [DVec2::new(0.25, 0.75), DVec2::new(0.9, 0.1)] {
            assert_near(uv_from_clip(clip_from_uv(uv)), uv);
            assert_near(
                clip_from_scene(scene_from_uv(uv, size), size),
                clip_from_uv(uv),
            );
        }
    }

    /// Up is the top row, down the bottom one, `+x` the middle of the image and `-x` its
    /// left and right edges, `+y` a quarter of the way across, `-y` three quarters.
    #[test]
    fn the_equirectangular_mapping_turns_around_z() {
        let uv_of = |x, y, z| equirectangular_uv_from_direction(DVec3::new(x, y, z));
        assert!((uv_of(0., 0., 1.).y).abs() < EPSILON);
        assert!((uv_of(0., 0., -1.).y - 1.).abs() < EPSILON);
        assert_near(uv_of(1., 0., 0.), DVec2::new(0.5, 0.5));
        assert_near(uv_of(0., -1., 0.), DVec2::new(0.75, 0.5));
        assert_near(uv_of(0., 1., 0.), DVec2::new(0.25, 0.5));
        // On the seam: either edge.
        assert!(((uv_of(-1., 0., 0.).x - 0.5).abs() - 0.5).abs() < EPSILON);
    }

    #[test]
    fn direction_from_equirectangular_uv_inverts_the_mapping() {
        for direction in [
            DVec3::new(1., 0., 0.),
            DVec3::new(0., 1., 0.),
            DVec3::new(0.3, -0.5, 0.2),
            DVec3::new(-0.1, 0.4, -0.8),
        ] {
            let back =
                direction_from_equirectangular_uv(equirectangular_uv_from_direction(direction));
            assert!(back.abs_diff_eq(direction.normalize(), EPSILON), "{back}");
        }
    }
}
