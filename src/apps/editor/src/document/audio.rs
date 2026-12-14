use super::AssetId;
use control::AudioEnding;
use serde::{Deserialize, Serialize};

/// Where the audio the project's scenes hear comes from. Which device "live" means is each
/// machine's own (`MachineSettings::audio_input`): never the project's, shared with collaborators.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AudioSource {
    /// This machine's audio input.
    #[default]
    Live,
    /// A file of the project, also played on this machine's speakers, in sync with the preview.
    File {
        asset: AssetId,
        /// The name of the file picked: what the user knows it by, which the project's copy of
        /// it, named after its asset, has lost.
        name: String,
        ending: AudioEnding,
    },
}

impl AudioSource {
    /// The project's file it plays, if it plays one.
    pub fn asset(&self) -> Option<AssetId> {
        match self {
            AudioSource::Live => None,
            AudioSource::File { asset, .. } => Some(*asset),
        }
    }
}
