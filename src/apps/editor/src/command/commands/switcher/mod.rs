//! Editing a Switcher scene: filling its cells with clips, moving and removing them, its layers
//! and its columns, and what its clips do while hidden. A layer's selection and transition
//! duration are set as any value is (`graph.set_slot_value`, on the layer's id), its transition
//! and blend picked as a Blend node's are (`graph.pick_implementation`).

pub(in crate::command) mod add_column;
pub(in crate::command) mod add_layer;
pub(in crate::command) mod fill_cell;
pub(in crate::command) mod move_clip;
pub(in crate::command) mod move_layer;
pub(in crate::command) mod remove_clip;
pub(in crate::command) mod remove_column;
pub(in crate::command) mod remove_layer;
pub(in crate::command) mod rename_column;
pub(in crate::command) mod rename_layer;
pub(in crate::command) mod set_while_hidden;

pub use add_column::AddColumn;
pub use add_layer::AddLayer;
pub use fill_cell::FillCell;
pub use move_clip::MoveClip;
pub use move_layer::MoveLayer;
pub use remove_clip::RemoveClip;
pub use remove_column::RemoveColumn;
pub use remove_layer::RemoveLayer;
pub use rename_column::RenameColumn;
pub use rename_layer::RenameLayer;
pub use set_while_hidden::SetWhileHidden;

use crate::command::{Availability, CommandContext};
use crate::document::{GridCell, NodeId, SceneId, SwitcherSource, layer_node_id};
use coollab_formats::{GridColumnId, LayerId};
use utils::{OptionExt, Result};

/// The Switcher scene `scene`.
fn switcher<'a>(ctx: &'a CommandContext, scene: SceneId) -> Result<&'a SwitcherSource> {
    ctx.document
        .switcher(scene)
        .with_context(|| format!("scene {scene} is no Switcher of the project"))
}

/// The Switcher holding the layer `layer`, and its id.
fn switcher_of_layer<'a>(
    ctx: &'a CommandContext,
    layer: LayerId,
) -> Result<(SceneId, &'a SwitcherSource)> {
    let scene = (ctx.document.scene_of(layer_node_id(layer)))
        .with_context(|| format!("layer {layer} is no longer in the project"))?;
    Ok((scene, switcher(ctx, scene)?))
}

/// The Switcher holding the clip `clip`, and its id.
fn switcher_of_clip<'a>(
    ctx: &'a CommandContext,
    clip: NodeId,
) -> Result<(SceneId, &'a SwitcherSource)> {
    let scene = (ctx.document.scene_of(clip))
        .with_context(|| format!("clip {clip} is no longer in the project"))?;
    let switcher = switcher(ctx, scene)?;
    switcher
        .clips()
        .get(&clip)
        .with_context(|| format!("{clip} is no clip of a Switcher"))?;
    Ok((scene, switcher))
}

/// Errs unless `cell` is a cell of `switcher`.
fn verify_cell(switcher: &SwitcherSource, cell: GridCell) -> Result<()> {
    switcher
        .layers()
        .get(&cell.layer)
        .with_context(|| format!("layer {} is no longer in the Switcher", cell.layer))?;
    verify_column(switcher, cell.column)
}

/// Errs unless `column` is a column of `switcher`.
fn verify_column(switcher: &SwitcherSource, column: GridColumnId) -> Result<()> {
    (switcher.settings().column_index(column))
        .with_context(|| format!("column {column} is no longer in the Switcher"))?;
    Ok(())
}

/// Available when `check` succeeds, else unavailable saying why.
fn available_when(check: Result<()>) -> Availability {
    match check {
        Ok(()) => Availability::Available,
        Err(error) => Availability::from(&error),
    }
}
