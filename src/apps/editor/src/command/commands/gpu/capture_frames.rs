use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use std::num::NonZeroU32;
use utils::Result;

/// Captures the preview's next frames - their step and render, not the
/// editor's paint - each in a capture of its own, in the graphics debugger
/// that launched Coollab: RenderDoc (in a debug build), or Xcode with Metal
/// capture enabled. A capture holds what each resource held when it began,
/// so one frame shows what it read of the frame before. Answers once the
/// captures are done, with the ops they ran: a static graph's frames run
/// none, and capture nothing.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CaptureFrames {
    /// The preview's frames to let pass before capturing.
    #[serde(default)]
    pub frames_from_now: u32,
    #[serde(default = "default_count")]
    pub count: NonZeroU32,
}

fn default_count() -> NonZeroU32 {
    NonZeroU32::MIN
}

impl Command for CaptureFrames {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.capture_preview_frames(self.frames_from_now, self.count.get())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if runtime::graphics_debugger().is_none() {
            return Availability::Unavailable {
                reason: "no graphics debugger can capture: launch a debug build of Coollab from RenderDoc (on macOS, from Xcode with Metal capture enabled)".to_owned(),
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

/// Writes captures into the debugger's folder, where there were none.
impl StaticRisk for CaptureFrames {
    const RISK: Risk = Risk::NonDestructive;
}
