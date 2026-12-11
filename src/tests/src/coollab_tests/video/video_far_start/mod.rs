//! The clip shown first at 8.5 seconds, as after a recompile far into it: the decoder seeks to
//! the keyframe at 8 seconds and decodes from there, never from the start - which froze the
//! preview, a decode of every frame before it on the UI thread.

use super::video_project;
use crate::Result;
use crate::coollab_tests::Project;
use runtime::operations::prelude::VideoEnding;

pub fn test() -> Result<Project> {
    video_project("counter.webm", VideoEnding::Loop)
}
