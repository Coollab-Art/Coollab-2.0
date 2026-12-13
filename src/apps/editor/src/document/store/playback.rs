use super::from_loro;
use loro::LoroDoc;
use runtime::PlaybackSpeed;
use serde::Deserialize;
use utils::{Result, ResultExt};

/// The root map of how the project plays: its `speed`, written once the user sets one. A project
/// none was set on plays at real time.
pub(in crate::document) const PLAYBACK: &str = "playback";
const SPEED: &str = "speed";

#[derive(Deserialize)]
struct PlaybackFields {
    speed: Option<PlaybackSpeed>,
}

pub(in crate::document) fn set_playback_speed(doc: &LoroDoc, speed: PlaybackSpeed) -> Result<()> {
    doc.get_map(PLAYBACK)
        .insert(SPEED, speed.get())
        .internal_context("could not write the project's speed")
}

pub(in crate::document) fn playback_speed(doc: &LoroDoc) -> Result<PlaybackSpeed> {
    let fields: PlaybackFields = from_loro(doc.get_map(PLAYBACK).get_deep_value())?;
    Ok(fields.speed.unwrap_or(PlaybackSpeed::REAL_TIME))
}
