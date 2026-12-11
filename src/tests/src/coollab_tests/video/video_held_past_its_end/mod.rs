//! The 10-second clip at 12.5 seconds, held, its last frame.

use super::video_project;
use crate::Result;
use crate::coollab_tests::Project;
use runtime::operations::prelude::VideoEnding;

pub fn test() -> Result<Project> {
    video_project("counter.webm", VideoEnding::Hold)
}
