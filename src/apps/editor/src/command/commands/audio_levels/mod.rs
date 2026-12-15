//! The bands of an Audio Levels UiNode: added, removed, renamed and moved, each changing its pins
//! and recompiling. A band's center and width are values of its inputs, set as any input's
//! (`graph.set_slot_value`), or both at once (`audio_levels.set_band_span`), recompiling nothing.

pub(in crate::command) mod add_band;
pub(in crate::command) mod move_band;
pub(in crate::command) mod remove_band;
pub(in crate::command) mod rename_band;
pub(in crate::command) mod set_band_span;

pub use add_band::{AddBand, new_band_id};
pub use move_band::MoveBand;
pub use remove_band::RemoveBand;
pub use rename_band::RenameBand;
pub use set_band_span::SetBandSpan;

use super::graph::edit_kind;
use crate::command::commands::require_nodes;
use crate::command::{Availability, CommandContext};
use crate::document::NodeId;
use coollab_formats::{AudioBand, AudioBands, BandId, InlineScene};
use scene_format::Placed;
use utils::{Result, internal_error};

/// The bands of the Audio Levels UiNode `node`; unavailable for a UiNode gone or of another kind.
fn available_bands<'a>(
    ctx: &'a CommandContext,
    node: NodeId,
) -> std::result::Result<&'a AudioBands, Availability> {
    if !ctx.document.contains(node) {
        return Err(require_nodes(ctx, [&node]));
    }
    let placed = ctx.document.placement(node);
    let Some(Placed::Inline(InlineScene::AudioLevels(bands))) =
        placed.map(|placed| &placed.placement.placed)
    else {
        return Err(Availability::unavailable(format!(
            "node {node} is no Audio Levels node"
        )));
    };
    Ok(bands)
}

/// Available while `node` is an Audio Levels UiNode.
fn require_audio_levels(ctx: &CommandContext, node: NodeId) -> Availability {
    available_bands(ctx, node)
        .err()
        .unwrap_or(Availability::Available)
}

/// The band `band` of the Audio Levels UiNode `node`; unavailable for a band it does not hold.
fn available_band<'a>(
    ctx: &'a CommandContext,
    node: NodeId,
    band: BandId,
) -> std::result::Result<&'a AudioBand, Availability> {
    (available_bands(ctx, node)?.band(band))
        .ok_or_else(|| Availability::unavailable(format!("node {node} has no band {band}")))
}

/// Available while `node` is an Audio Levels UiNode holding the band `band`.
fn require_band(ctx: &CommandContext, node: NodeId, band: BandId) -> Availability {
    available_band(ctx, node, band)
        .err()
        .unwrap_or(Availability::Available)
}

/// Sets the bands of the Audio Levels UiNode `node` to what `edit` makes of them.
fn edit_bands(
    ctx: &mut CommandContext,
    node: NodeId,
    what: &str,
    edit: impl FnOnce(&AudioBands) -> Result<AudioBands>,
) -> Result<()> {
    edit_kind(ctx, node, what, |kind| {
        let Some(InlineScene::AudioLevels(bands)) = kind.inline_mut() else {
            return Err(internal_error!(
                "{what} of node {node}, which is no Audio Levels node"
            ));
        };
        *bands = edit(bands)?;
        Ok(())
    })
}

/// Available for a band name that is not empty.
fn require_name(name: &str) -> Availability {
    if name.trim().is_empty() {
        return Availability::unavailable("a band's name cannot be empty");
    }
    Availability::Available
}
