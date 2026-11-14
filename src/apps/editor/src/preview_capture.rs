//! `gpu.capture_frames` under way: one at a time, the others queued.

use crate::command::{CommandOutput, FrameAnswerSender};
use runtime::{Counter, CounterSnapshot, GpuCapture, Runtime};
use std::collections::VecDeque;
use utils::{Error, user_error};

/// A capture a command asked for.
pub struct CaptureRequest {
    /// The preview's frames to let pass first.
    pub frames_from_now: u32,
    /// The frames to capture, each in a capture of its own.
    pub count: u32,
    pub reply: FrameAnswerSender,
}

#[derive(Default)]
pub struct PreviewCaptures {
    queued: VecDeque<CaptureRequest>,
    running: Option<RunningCapture>,
}

struct RunningCapture {
    request: CaptureRequest,
    frames_waited: u32,
    frames_captured: u32,
    /// What the runtime had counted before the first captured frame.
    counted_before: Option<CounterSnapshot>,
}

impl PreviewCaptures {
    pub fn queue(&mut self, requests: Vec<CaptureRequest>) {
        self.queued.extend(requests);
    }

    /// Call before the preview's step: starts the next queued request, and
    /// the capture of this frame once its `frames_from_now` have passed,
    /// for [`Self::after_frame`] to end.
    pub fn before_frame(&mut self, runtime: &Runtime) -> Option<GpuCapture> {
        if self.running.is_none() {
            self.running = self.queued.pop_front().map(|request| RunningCapture {
                request,
                frames_waited: 0,
                frames_captured: 0,
                counted_before: None,
            });
        }
        let running = self.running.as_mut()?;
        if running.request.reply.is_abandoned() {
            self.running = None;
            return None;
        }
        if running.frames_waited < running.request.frames_from_now {
            return None;
        }
        match runtime.gpu().start_capture() {
            Ok(capture) => {
                running
                    .counted_before
                    .get_or_insert_with(|| runtime.counter_snapshot());
                Some(capture)
            }
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    /// Call after the preview's render, with what [`Self::before_frame`]
    /// returned: ends this frame's capture, and answers once all the frames
    /// asked for are captured.
    pub fn after_frame(&mut self, runtime: &Runtime, capture: Option<GpuCapture>) {
        let Some(mut running) = self.running.take() else {
            return;
        };
        let Some(capture) = capture else {
            running.frames_waited += 1;
            self.running = Some(running);
            return;
        };
        if let Err(error) = capture.end(runtime.gpu()) {
            return running.request.reply.send(Err(error));
        }
        running.frames_captured += 1;
        if running.frames_captured < running.request.count {
            self.running = Some(running);
            return;
        }
        let counted = running
            .counted_before
            .map(|before| runtime.counter_snapshot().since(&before));
        let count = |counter| counted.as_ref().map(|counted| counted.get(counter));
        running
            .request
            .reply
            .send(Ok(CommandOutput::Json(serde_json::json!({
                "debugger": runtime::graphics_debugger().map(|debugger| debugger.to_string()),
                "captures": running.frames_captured,
                // A frame whose outputs were all at hand submits nothing: an
                // empty capture explains itself.
                "ops_executed": count(Counter::OpsExecuted),
                "submits": count(Counter::Submits),
            }))));
    }

    /// The preview made no frame - nothing compiled, a device lost: the
    /// frames asked for would not follow each other.
    pub fn no_frame(&mut self) {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.frames_captured > 0)
        {
            self.fail(user_error!(
                "the preview stopped making frames during the capture"
            ));
        }
    }

    fn fail(&mut self, error: Error) {
        if let Some(running) = self.running.take() {
            running.request.reply.send(Err(error));
        }
    }
}
