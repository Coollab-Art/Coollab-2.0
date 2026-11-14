use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::preview_capture::CaptureRequest;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Captures the preview's next frames - their step and render, not the
/// editor's paint - in the graphics debugger that launched Coollab
/// (RenderDoc, or Xcode with Metal capture enabled), all in one capture.
/// Answers once the capture is done, saying which debugger holds it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CaptureFrames {
    /// The preview's frames to let pass before capturing.
    #[serde(default)]
    pub frames_from_now: u32,
    /// How many consecutive frames the capture holds: several for a bug in
    /// what a frame reads from the one before.
    #[serde(default = "one")]
    pub count: u32,
}

fn one() -> u32 {
    1
}

impl Command for CaptureFrames {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (reply, pending) = ctx.frame_answer("Capture the preview's frames")?;
        ctx.capture_requests.push(CaptureRequest {
            frames_from_now: self.frames_from_now,
            count: self.count.max(1),
            reply,
        });
        Ok(pending)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.preview.graphics_debugger().is_none() {
            return Availability::Unavailable {
                reason: "no graphics debugger is attached: launch Coollab from RenderDoc (on macOS, from Xcode with Metal capture enabled)".to_owned(),
            };
        }
        if !ctx.preview.has_simulation() {
            return Availability::Unavailable {
                reason: "nothing to capture: the graph has not compiled yet".to_owned(),
            };
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Capture the preview's next frames in the graphics debugger".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for CaptureFrames {
    const RISK: Risk = Risk::ReadOnly;
}
