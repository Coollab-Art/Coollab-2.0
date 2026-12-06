//! The units and axes as WGSL (`frame.wgsl`): the twin of `slots`'s `frame.rs`, the one place a
//! shader converts between pixels, texture uvs, GL normalized coordinates, clip space, the scene
//! frame and an equirectangular image's directions. A shader declaring it calls them, never restates their
//! arithmetic.

/// Each function of `slots`'s `frame.rs`, named and computed as its namesake.
pub const FRAME_WGSL: &str = include_str!("frame.wgsl");

#[cfg(test)]
mod tests {
    use super::FRAME_WGSL;
    use crate::test_utils::run_on_the_gpu;
    use glam::{DVec2, DVec3};
    use slots::Region2D;

    /// A call of the WGSL function `name` and what its `slots` namesake computed for the same
    /// arguments.
    struct Call {
        name: &'static str,
        arguments: Vec<Vec<f64>>,
        cpu: Vec<f64>,
    }

    fn call(name: &'static str, arguments: &[&[f64]], cpu: &[f64]) -> Call {
        Call {
            name,
            arguments: arguments.iter().map(|argument| argument.to_vec()).collect(),
            cpu: cpu.to_vec(),
        }
    }

    /// Each call's result, its components in order, evaluated on a device in one dispatch.
    fn on_the_gpu(calls: &[Call]) -> Vec<Vec<f64>> {
        let wgsl_value = |components: &[f64]| {
            let components = (components.iter())
                .map(|component| format!("{:?}", *component as f32))
                .collect::<Vec<_>>()
                .join(", ");
            match components.matches(',').count() {
                0 => components,
                count => format!("vec{}f({components})", count + 1),
            }
        };
        let mut body = String::new();
        let mut offset = 0;
        for (index, call) in calls.iter().enumerate() {
            let arguments = (call.arguments.iter())
                .map(|argument| wgsl_value(argument))
                .collect::<Vec<_>>()
                .join(", ");
            body += &format!("    let result_{index} = {}({arguments});\n", call.name);
            for component in 0..call.cpu.len() {
                let read = match call.cpu.len() {
                    1 => format!("result_{index}"),
                    _ => format!("result_{index}[{component}]"),
                };
                body += &format!("    results[{offset}] = bitcast<u32>({read});\n");
                offset += 1;
            }
        }
        let words = run_on_the_gpu(FRAME_WGSL, &[], &body, offset);
        let mut words = words.into_iter().map(|word| f32::from_bits(word).into());
        (calls.iter())
            .map(|call| words.by_ref().take(call.cpu.len()).collect())
            .collect()
    }

    /// Each WGSL function computes what its `slots` namesake does, on a square and a wide image,
    /// at corners, centres and points past the image.
    #[test]
    fn the_wgsl_frame_agrees_with_the_cpu_one() {
        let mut calls = Vec::new();
        for size in [DVec2::new(64., 64.), DVec2::new(1920., 1080.)] {
            for point in [
                DVec2::ZERO,
                DVec2::new(0.5, 0.5),
                size,
                DVec2::new(-0.7, 1.3),
            ] {
                let arguments: &[&[f64]] = &[&point.to_array(), &size.to_array()];
                calls.extend([
                    call(
                        "scene_from_pixel",
                        arguments,
                        &slots::scene_from_pixel(point, size).to_array(),
                    ),
                    call(
                        "pixel_from_scene",
                        arguments,
                        &slots::pixel_from_scene(point, size).to_array(),
                    ),
                    call(
                        "uv_from_scene",
                        arguments,
                        &slots::uv_from_scene(point, size).to_array(),
                    ),
                    call(
                        "scene_from_uv",
                        arguments,
                        &slots::scene_from_uv(point, size).to_array(),
                    ),
                    call(
                        "gl_uv_from_scene",
                        arguments,
                        &slots::gl_uv_from_scene(point, size).to_array(),
                    ),
                    call(
                        "scene_from_gl_uv",
                        arguments,
                        &slots::scene_from_gl_uv(point, size).to_array(),
                    ),
                    call(
                        "clip_from_scene",
                        arguments,
                        &slots::clip_from_scene(point, size).to_array(),
                    ),
                ]);
                let region = Region2D {
                    min: DVec2::new(-1.5, -0.8),
                    max: DVec2::new(2., 1.25),
                };
                // WGSL takes a region as its corners.
                let in_region: &[&[f64]] = &[
                    &point.to_array(),
                    &region.min.to_array(),
                    &region.max.to_array(),
                ];
                calls.extend([
                    call(
                        "uv_from_scene_in_region",
                        in_region,
                        &slots::uv_from_scene_in_region(point, region).to_array(),
                    ),
                    call(
                        "scene_from_uv_in_region",
                        in_region,
                        &slots::scene_from_uv_in_region(point, region).to_array(),
                    ),
                ]);
                let point_only: &[&[f64]] = &[&point.to_array()];
                calls.extend([
                    call(
                        "clip_from_uv",
                        point_only,
                        &slots::clip_from_uv(point).to_array(),
                    ),
                    call(
                        "uv_from_clip",
                        point_only,
                        &slots::uv_from_clip(point).to_array(),
                    ),
                ]);
            }
            calls.push(call(
                "pixels_per_scene_unit",
                &[&size.to_array()],
                &[slots::pixels_per_scene_unit(size)],
            ));
        }
        for direction in [DVec3::new(1., 0., 0.), DVec3::new(0.3, -0.5, 0.2)] {
            calls.push(call(
                "equirectangular_uv_from_direction",
                &[&direction.to_array()],
                &slots::equirectangular_uv_from_direction(direction).to_array(),
            ));
        }
        let uv = DVec2::new(0.3, 0.6);
        calls.push(call(
            "direction_from_equirectangular_uv",
            &[&uv.to_array()],
            &slots::direction_from_equirectangular_uv(uv).to_array(),
        ));
        for (call, gpu) in calls.iter().zip(on_the_gpu(&calls)) {
            for (gpu, cpu) in gpu.iter().zip(&call.cpu) {
                // `f32` on the device: relative to the magnitude, a pixel position reaching 1920.
                assert!(
                    (gpu - cpu).abs() <= 1e-5 * cpu.abs().max(1.),
                    "{} of {:?}: {gpu} on the GPU, {cpu} on the CPU",
                    call.name,
                    call.arguments
                );
            }
        }
    }
}
