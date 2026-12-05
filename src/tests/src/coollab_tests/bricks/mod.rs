//! Bricks, the WGSL scene files: each placed inlined, its ValueFunction spliced into the shader of
//! what reads it, a shape drawn where a colour is read, baked where stored data is. A function
//! wired where a Brick reads one value is lifted, or read by the domain rule.

use crate::coollab_tests;

coollab_tests!(
    colors_mixed_toward_transparent,
    disk_into_isf,
    gradient_mapped_distances,
    mixed_the_short_way,
    noise_radius_disk,
    ring_of_diamonds,
    rotated_twice,
    screen_of_two_images,
    sine_of_time_as_radius,
    outlined_disk {
        test_wired,
        test_unwired
    }
);
