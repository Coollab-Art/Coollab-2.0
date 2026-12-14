use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AudioSource, Edit};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set where the audio the project's scenes hear comes from: this machine's audio input, or a
/// file of the project - imported with `audio.import_file` -, played on the speakers in sync with
/// the preview, looping or silent past its end. The project's, undone and shared with the people
/// working on it; which input device "live" means is each machine's own.
#[derive(Clone, Hash, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetSource {
    pub source: AudioSource,
}

impl Command for SetSource {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetAudioSource(self.source))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if *ctx.document.audio_source() == self.source {
            return Availability::nothing_to_do("the project hears this audio already");
        }
        match self.source.asset() {
            Some(asset) if ctx.document.asset(asset).is_none() => Availability::unavailable(
                format!("the project holds no file {asset}: import one with audio.import_file"),
            ),
            Some(_) | None => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        match self.source {
            AudioSource::Live => "Hear the audio input".to_owned(),
            AudioSource::File { .. } => "Hear the project's audio file".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetSource {
    const RISK: Risk = Risk::Undoable;
}
