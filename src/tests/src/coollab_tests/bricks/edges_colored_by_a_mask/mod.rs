//! The shipped Combine Color, its lightness the shipped Checkerboard's and its hue a shipped
//! Noise's, wired both into the `color` of the shipped Mask and, read as its lightness, into the
//! image of the shipped Edges, itself Mask's `mask`: a double line along each border between the
//! squares over transparent, the image's own colour there - black on the dark square's side, a
//! light colour on the other, its hue drifting along the lines.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;
use slots::prelude::{LengthValue, Value};

pub fn test() -> Result<Project> {
    shipped_chain(
        &["Checkerboard", "Noise", "Combine Color", "Edges", "Mask"],
        &[
            (0, "main", 2, "lightness"),
            (1, "main", 2, "hue"),
            (2, "main", 3, "image"),
            (2, "main", 4, "color"),
            (3, "main", 4, "mask"),
        ],
        &[(1, "size", Value::Length(LengthValue(0.4)))],
    )
}
