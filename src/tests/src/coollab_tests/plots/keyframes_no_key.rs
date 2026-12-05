//! The Keyframes of no key: 0 everywhere, a flat line on the horizontal axis.

use super::{Extrapolation, keyframes};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes(serde_json::json!([]), Extrapolation::Repeat)
}
