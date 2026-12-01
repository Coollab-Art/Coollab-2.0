//! Bricks, the WGSL scene files: each placed inlined, its ValueFunction spliced into the shader of
//! what reads it, a shape drawn where a colour is read, baked where stored data is.

use crate::coollab_tests;

coollab_tests!(
    disk_into_isf,
    ring_of_diamonds,
    outlined_disk {
        test_wired,
        test_unwired
    }
);
