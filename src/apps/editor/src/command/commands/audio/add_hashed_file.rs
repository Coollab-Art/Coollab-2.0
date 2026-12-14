use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Asset, AssetId, AudioSource, Edit};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Add the audio file `audio.import_file` hashed, copied into the project afterwards - or the
/// file the project already stores of the same bytes -, and make it what the project hears, its
/// ending kept: one undo step.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddHashedFile {
    pub path: PathBuf,
    /// The hash of its bytes (`utils::hash_file`).
    #[serde(with = "utils::hash_as_string")]
    #[schemars(with = "String")]
    pub content_hash: u64,
}

impl Command for AddHashedFile {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let name = utils::display_filename(&self.path);
        let asset = match ctx.document.asset_holding(self.content_hash) {
            Some(asset) => asset,
            None => {
                let id = AssetId::new()?;
                let asset = Asset::stored(
                    &self.path,
                    Some(self.content_hash),
                    0,
                    ctx.document.own_name(),
                );
                ctx.apply(Edit::AddAsset { id, asset })?;
                id
            }
        };
        let ending = match ctx.document.audio_source() {
            AudioSource::File { ending, .. } => *ending,
            AudioSource::Live => Default::default(),
        };
        ctx.apply(Edit::SetAudioSource(AudioSource::File {
            asset,
            name,
            ending,
        }))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Hear a new audio file".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddHashedFile {
    const RISK: Risk = Risk::Undoable;
}
