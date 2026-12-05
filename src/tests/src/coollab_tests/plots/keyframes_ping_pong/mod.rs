//! The Keyframes's keys at 0, 1 and 0.5 between the arguments 0 and 1, seen from -1 to 2: past
//! its keys, repeated back and forth, every other repetition mirrored.

use super::{Extrapolation, keyframes_past_their_keys};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes_past_their_keys(Extrapolation::PingPong)
}
