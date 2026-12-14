use super::{from_loro, write_fields};
use crate::document::{AssetId, AudioEnding, AudioSource};
use loro::LoroDoc;
use serde::{Deserialize, Serialize};
use utils::Result;

/// The root map of where the project's audio comes from: `source`, its kind, and for a file the
/// `asset`, its `name` and the `ending`, each its own key, written only when it changes, so two
/// peers picking the file and its ending both keep theirs. A project none was set on hears the
/// live input.
pub(in crate::document) const AUDIO: &str = "audio";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SourceKind {
    Live,
    File,
}

/// The fields of [`AUDIO`]. The live input leaves the file's keys as they are: a peer picking a
/// file while another picks the live input then keeps its asset whichever source wins, never a
/// file source without one.
#[derive(Serialize, Deserialize)]
struct AudioFields {
    source: Option<SourceKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    asset: Option<AssetId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ending: Option<AudioEnding>,
}

pub(in crate::document) fn set_audio_source(doc: &LoroDoc, source: &AudioSource) -> Result<()> {
    let fields = match source {
        AudioSource::Live => AudioFields {
            source: Some(SourceKind::Live),
            asset: None,
            name: None,
            ending: None,
        },
        AudioSource::File {
            asset,
            name,
            ending,
        } => AudioFields {
            source: Some(SourceKind::File),
            asset: Some(*asset),
            name: Some(name.clone()),
            ending: Some(*ending),
        },
    };
    write_fields(&doc.get_map(AUDIO), &fields).map(drop)
}

pub(in crate::document) fn audio_source(doc: &LoroDoc) -> Result<AudioSource> {
    let fields: AudioFields = from_loro(doc.get_map(AUDIO).get_deep_value())?;
    Ok(match (fields.source, fields.asset) {
        (Some(SourceKind::File), Some(asset)) => AudioSource::File {
            asset,
            name: fields.name.unwrap_or_default(),
            ending: fields.ending.unwrap_or_default(),
        },
        // A file whose asset no peer wrote yet is no file to hear.
        (Some(SourceKind::File), None) | (Some(SourceKind::Live) | None, _) => AudioSource::Live,
    })
}
