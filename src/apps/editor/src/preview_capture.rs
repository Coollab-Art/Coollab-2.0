//! `gpu.capture_frames`: the preview's next frames - its step and render
//! only, not egui's paint - in the graphics debugger that launched the
//! editor. One capture at a time, the others queued, each answered once its
//! last frame is done.

use crate::command::{CommandOutput, FrameAnswerSender};
use runtime::{GpuCapture, GpuDevice};
use std::collections::VecDeque;

/// A capture a command asked for.
pub struct CaptureRequest {
    /// The preview's frames to let pass first.
    pub frames_from_now: u32,
    /// Consecutive frames in the one capture: a feedback bug is frame N
    /// reading frame N-1.
    pub count: u32,
    pub reply: FrameAnswerSender,
}

#[derive(Default)]
pub struct PreviewCaptures {
    queued: VecDeque<CaptureRequest>,
    running: Option<Running>,
}

struct Running {
    request: CaptureRequest,
    frames_waited: u32,
    frames_captured: u32,
    /// Under way from the first frame captured to the last.
    capture: Option<GpuCapture>,
}

impl PreviewCaptures {
    pub fn ask(&mut self, requests: Vec<CaptureRequest>) {
        self.queued.extend(requests);
    }

    /// Before the preview's step: starts the capture its frame begins.
    pub fn before_frame(&mut self, gpu: &GpuDevice) {
        if self.running.is_none() {
            self.running = self.queued.pop_front().map(|request| Running {
                request,
                frames_waited: 0,
                frames_captured: 0,
                capture: None,
            });
        }
        let Some(running) = &mut self.running else {
            return;
        };
        if running.request.reply.is_abandoned() {
            self.running = None;
            return;
        }
        if running.capture.is_some() || running.frames_waited < running.request.frames_from_now {
            return;
        }
        match gpu.start_capture() {
            Ok(capture) => running.capture = Some(capture),
            Err(error) => {
                if let Some(running) = self.running.take() {
                    running.request.reply.send(Err(error));
                }
            }
        }
    }

    /// After the preview's render: counts the frame, and ends the capture
    /// once it holds all it was asked for.
    pub fn after_frame(&mut self, gpu: &GpuDevice) {
        let Some(running) = &mut self.running else {
            return;
        };
        if running.capture.is_none() {
            running.frames_waited += 1;
            return;
        }
        running.frames_captured += 1;
        if running.frames_captured < running.request.count {
            return;
        }
        let debugger = gpu.graphics_debugger().unwrap_or("the graphics debugger");
        if let Some(running) = self.running.take() {
            // Dropping it waits for the GPU, then ends the capture.
            drop(running.capture);
            running
                .request
                .reply
                .send(Ok(CommandOutput::Json(serde_json::json!({
                    "debugger": debugger,
                    "frames": running.frames_captured,
                    "where": format!("the capture is in {debugger}'s list of captures"),
                }))));
        }
    }
}
