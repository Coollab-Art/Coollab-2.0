//! The clip at 0, 0.5 and 3.7 seconds, a video frame a frame: the frame its counter says, its
//! colours as the file's.

use super::video_project;
use crate::Result;
use crate::coollab_tests::Project;
use runtime::operations::prelude::VideoEnding;

pub fn test() -> Result<Project> {
    video_project("counter.webm", VideoEnding::Loop)
}
