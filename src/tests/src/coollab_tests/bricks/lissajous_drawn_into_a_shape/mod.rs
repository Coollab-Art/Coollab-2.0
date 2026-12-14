//! The shipped Lissajous curve, three waves across and five up and down, drawn into a shape by the
//! shipped Curve to Shape at its 64 samples. The picture: a white knot of thin lines on
//! transparent, centred, filling four fifths of the image's height, the points where the 64
//! segments meet visible as slight corners at its sharpest turns.
//!
//! Its sources: Curve to Shape placed by hand between the Lissajous and the image Output; and the
//! Lissajous wired straight into the Output, its wire going through Curve to Shape on its own
//! (`slots::Bridge`) - so both draw the same knot.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::{Project, with_bridge_copies};

pub fn test_by_hand() -> Result<Project> {
    shipped_chain(
        &["Lissajous", "Curve to Shape"],
        &[(0, "main", 1, "curve")],
        &[],
    )
}

pub fn test_straight() -> Result<Project> {
    with_bridge_copies(shipped_chain(&["Lissajous"], &[], &[])?)
}
