//! The shipped Lissajous curve, three waves across and five up and down, drawn into a shape by the
//! shipped Curve to Shape at its 64 samples. The picture: a white knot of thin lines on
//! transparent, centred, filling four fifths of the image's height, the points where the 64
//! segments meet visible as slight corners at its sharpest turns.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_chain(
        &["Lissajous", "Curve to Shape"],
        &[(0, "main", 1, "curve")],
        &[],
    )
}
