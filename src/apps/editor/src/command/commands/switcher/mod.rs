//! Editing a Switcher scene: filling its cells with clips, moving and removing them, its layers
//! and its columns, and what its clips do while hidden. A layer's selection and transition
//! duration are set as any value is (`graph.set_slot_value`, on the layer), its transition
//! and blend picked as a Blend node's are (`graph.pick_implementation`).

pub(in crate::command) mod add_column;
pub(in crate::command) mod add_layer;
pub(in crate::command) mod fill_cell;
pub(in crate::command) mod move_clip;
pub(in crate::command) mod move_column;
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
pub use move_column::MoveColumn;
pub use move_layer::MoveLayer;
pub use remove_clip::RemoveClip;
pub use remove_column::RemoveColumn;
pub use remove_layer::RemoveLayer;
pub use rename_column::RenameColumn;
pub use rename_layer::RenameLayer;
pub use set_while_hidden::{SetWhileHidden, WhileHiddenOf};

use crate::command::CommandContext;
use crate::document::{GridCell, NodeId, ProjectedClip, SceneId, SwitcherSource};
use coollab_formats::{GridColumnId, LayerId};
use utils::{OptionExt, Result, ResultExt, user_error};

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
    let scene = (ctx.document.scene_of(layer))
        .with_context(|| format!("layer {layer} is no longer in the project"))?;
    Ok((scene, switcher(ctx, scene)?))
}

/// The Switcher holding the clip `clip`, its id, and the clip as it projects it.
fn switcher_of_clip<'a>(
    ctx: &'a CommandContext,
    clip: NodeId,
) -> Result<(SceneId, &'a SwitcherSource, &'a ProjectedClip)> {
    let scene = (ctx.document.scene_of(clip))
        .with_context(|| format!("clip {clip} is no longer in the project"))?;
    let switcher = switcher(ctx, scene)?;
    let projected = (switcher.clips().get(&clip))
        .with_context(|| format!("{clip} is no clip of a Switcher"))?;
    Ok((scene, switcher, projected))
}

/// Errs unless `cell` is a cell of `switcher`.
fn verify_cell(switcher: &SwitcherSource, cell: GridCell) -> Result<()> {
    if !switcher.has_cell(cell) {
        return Err(user_error!(
            "the cell of layer {} and column {} is no longer in the Switcher",
            cell.layer,
            cell.column
        ));
    }
    Ok(())
}

/// Errs unless `cell` is an empty cell of the Switcher `scene`.
pub(in crate::command) fn verify_free_cell(
    ctx: &CommandContext,
    scene: SceneId,
    cell: GridCell,
) -> Result<()> {
    let switcher = switcher(ctx, scene)?;
    verify_cell(switcher, cell)?;
    if switcher.clips_in(cell).next().is_some() {
        return Err(user_error!("the cell holds a clip already")
            .fix("remove its clip, or fill another cell"));
    }
    Ok(())
}

/// Errs unless `column` is a column of `switcher`.
fn verify_column(switcher: &SwitcherSource, column: GridColumnId) -> Result<()> {
    (switcher.settings().column_index(column))
        .with_context(|| format!("column {column} is no longer in the Switcher"))?;
    Ok(())
}

/// What a Switcher's places of one kind are called, in a refusal of a place among them.
struct Places {
    /// `layers`, `columns`.
    plural: &'static str,
    /// The place 0 is: `the bottom`, `the leftmost`.
    first: &'static str,
}

const LAYER_PLACES: Places = Places {
    plural: "layers",
    first: "the bottom",
};

const COLUMN_PLACES: Places = Places {
    plural: "columns",
    first: "the leftmost",
};

/// The order moving one of `places` to the place `to` among the others, `others` their orders in
/// their order (`utils::order_at_place`).
fn order_at_place(others: &[f64], to: usize, places: &Places) -> Result<f64> {
    utils::order_at_place(others, to)
        .with_context(|| {
            format!(
                "the Switcher has {} {}: no place {to}",
                others.len() + 1,
                places.plural
            )
        })
        .fix(format!("give a place from 0, {}", places.first))
}
