//! Two shipped Noises wired into the shipped Combine Color: a large one, of seed 1, into its
//! `lightness`, a small one into its `hue`, both lifted. Small patches of every hue, at the
//! default chroma, each darker or lighter as the large noise says: what a Color Ramp of one value
//! could not draw.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;
use slots::prelude::{IntegerValue, LengthValue, Value};

pub fn test() -> Result<Project> {
    shipped_chain(
        &["Noise", "Noise", "Combine Color"],
        &[(0, "main", 2, "lightness"), (1, "main", 2, "hue")],
        &[
            (0, "size", Value::Length(LengthValue(0.8))),
            (0, "seed", Value::Integer(IntegerValue(1))),
            (1, "size", Value::Length(LengthValue(0.15))),
        ],
    )
}
