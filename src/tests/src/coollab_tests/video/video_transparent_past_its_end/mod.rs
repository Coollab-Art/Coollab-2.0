//! The 10-second clip at 12.5 seconds, transparent, nothing.

use super::video_project;
use crate::Result;
use crate::coollab_tests::Project;
use runtime::operations::prelude::VideoEnding;

pub fn test() -> Result<Project> {
    video_project("counter.webm", VideoEnding::Transparent)
}
