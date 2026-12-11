//! As `video_frames`, the clip encoded in H.264 in an MP4: its own references, the two
//! codecs' losses telling them apart.

use super::video_project;
use crate::Result;
use crate::coollab_tests::Project;
use runtime::operations::prelude::VideoEnding;

pub fn test() -> Result<Project> {
    video_project("counter.mp4", VideoEnding::Loop)
}
