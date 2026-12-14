use super::{from_loro, to_loro};
use crate::document::{AssetId, AudioSource};
use control::AudioEnding;
use loro::{LoroDoc, LoroMap};
use serde::{Deserialize, Serialize};
use utils::{Result, ResultExt};

/// The root map of where the project's audio comes from: `source`, its kind, and for a file the
/// `asset`, its `name` and the `ending`, each its own key, written only when it changes, so two peers picking
/// the file and its ending both keep theirs. A project none was set on hears the live input.
pub(in crate::document) const AUDIO: &str = "audio";
const SOURCE: &str = "source";
const ASSET: &str = "asset";
const NAME: &str = "name";
const ENDING: &str = "ending";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SourceKind {
    Live,
    File,
}

#[derive(Deserialize)]
struct AudioFields {
    source: Option<SourceKind>,
    asset: Option<AssetId>,
    name: Option<String>,
    ending: Option<AudioEnding>,
}

pub(in crate::document) fn set_audio_source(doc: &LoroDoc, source: &AudioSource) -> Result<()> {
    let map = doc.get_map(AUDIO);
    let stored = read(&map)?;
    let (kind, file) = match source {
        AudioSource::Live => (SourceKind::Live, None),
        AudioSource::File {
            asset,
            name,
            ending,
        } => (SourceKind::File, Some((*asset, name, *ending))),
    };
    let write = |key: &str, value: loro::LoroValue| {
        map.insert(key, value)
            .internal_context("could not write the project's audio source")
    };
    if stored.source != Some(kind) {
        write(SOURCE, to_loro(&kind)?)?;
    }
    if let Some((asset, name, ending)) = file {
        if stored.asset != Some(asset) {
            write(ASSET, to_loro(&asset)?)?;
        }
        if stored.name.as_ref() != Some(name) {
            write(NAME, to_loro(name)?)?;
        }
        if stored.ending != Some(ending) {
            write(ENDING, to_loro(&ending)?)?;
        }
    }
    Ok(())
}

pub(in crate::document) fn audio_source(doc: &LoroDoc) -> Result<AudioSource> {
    let fields = read(&doc.get_map(AUDIO))?;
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

fn read(map: &LoroMap) -> Result<AudioFields> {
    from_loro(map.get_deep_value())
}
