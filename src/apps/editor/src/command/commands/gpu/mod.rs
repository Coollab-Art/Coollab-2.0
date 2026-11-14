//! The `gpu.*` group: the GPU as a graphics debugger sees it. See
//! `guidelines/profiling.md`.

pub(in crate::command) mod capture_frames;

pub use capture_frames::CaptureFrames;
