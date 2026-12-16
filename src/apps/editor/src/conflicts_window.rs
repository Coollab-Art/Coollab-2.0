//! The merge review: what this session and another changed at once, each
//! with both values, to keep the one the project kept or use the other
//! (`207-Project Document and Sync.md`). Shown while any is unsettled.

use crate::command::{CommandQueue, commands};
use crate::document::{
    CellConflict, CellSettlement, Conflict, Document, Field, FieldConflict, HolderId, NodeId,
    OrphanConflict, OrphanSettlement,
};
use crate::project::Session;
use crate::widgets::{Enabled, add_enabled};

/// What the conflicting field is, as the user knows it: "the position of
/// node blur.fs".
pub fn describe(document: &Document, field: &Field) -> String {
    let node_name = |holder: HolderId| {
        let name = document.name_of(holder);
        match holder {
            HolderId::Node(_) => name.map_or_else(
                || "a deleted node".to_owned(),
                |name| format!("node {name}"),
            ),
            HolderId::Layer(_) => name.map_or_else(
                || "a deleted layer".to_owned(),
                |name| format!("layer {name}"),
            ),
        }
    };
    match field {
        Field::NodePosition(node) => format!("the position of {}", node_name((*node).into())),
        Field::NodeEnabled(node) => format!("whether {} is enabled", node_name((*node).into())),
        Field::NodeFilter(node) => format!("the filter of {}", node_name((*node).into())),
        Field::NodeResolutionScale(node) => {
            format!("the resolution scale of {}", node_name((*node).into()))
        }
        Field::NodeBake(node) => format!("the bake switch of {}", node_name((*node).into())),
        Field::NodeKind(node, key) => format!("the {key} of {}", node_name((*node).into())),
        Field::SlotValue(node, input) => {
            let slot = document
                .derived(*node)
                .and_then(|derived| derived.scene_input(*input))
                .map_or_else(
                    || "an input".to_owned(),
                    |slot| slot.contract.id.to_string(),
                );
            format!("{slot} on {}", node_name(*node))
        }
        Field::SplitPin(node, pin) => {
            format!(
                "whether {} on {} is split",
                pin.path,
                node_name((*node).into())
            )
        }
        Field::SceneName(scene) => format!(
            "the name of scene {}",
            document
                .scene(*scene)
                .map_or("(deleted)", |scene| scene.name())
        ),
        Field::SceneResolutionScale(scene) => format!(
            "the resolution scale of scene {}",
            document
                .scene(*scene)
                .map_or("(deleted)", |scene| scene.name())
        ),
        Field::ClipCell(clip) => format!("the cell of {}", node_name((*clip).into())),
        Field::OfGone(path) => format!("a change to something deleted since ({path})"),
        Field::Other(path) => format!("another change ({path})"),
    }
}

/// What two clips filling one cell is, as the user knows it: "column 2 of layer Layer 1 of
/// Switcher 'Live', filled by both 'disk.fs' and 'blur.fs'".
pub fn describe_cell(document: &Document, conflict: &CellConflict) -> String {
    let clip_name = |clip: NodeId| {
        (document.name_of(clip))
            .map_or_else(|| "a deleted clip".to_owned(), |name| format!("'{name}'"))
    };
    let switcher = document.switcher(conflict.scene);
    let layer = (switcher.and_then(|switcher| switcher.layers().get(&conflict.cell.layer)))
        .map_or_else(
            || "a deleted layer".to_owned(),
            |layer| format!("layer {}", layer.name),
        );
    let column = switcher
        .and_then(|switcher| {
            let columns = &switcher.settings().columns;
            let index = switcher.settings().column_index(conflict.cell.column)?;
            Some(match &columns[index].name {
                Some(name) => format!("column {name}"),
                None => format!("column {}", index + 1),
            })
        })
        .unwrap_or_else(|| "a deleted column".to_owned());
    let scene = (document.scene(conflict.scene)).map_or("(deleted)", |scene| scene.name());
    format!(
        "{column} of {layer} of Switcher '{scene}', filled by both {} and {}",
        clip_name(conflict.shown),
        clip_name(conflict.hidden),
    )
}

/// What a clip left in no cell is, as the user knows it: "'disk.fs' of Switcher 'Live', whose
/// layer was removed".
pub fn describe_orphan(document: &Document, conflict: &OrphanConflict) -> String {
    let clip = (document.name_of(conflict.clip))
        .map_or_else(|| "a deleted clip".to_owned(), |name| format!("'{name}'"));
    let switcher = document.switcher(conflict.scene);
    let layer_is_gone = switcher.is_some_and(|switcher| {
        (switcher.clips().get(&conflict.clip))
            .is_some_and(|clip| !switcher.layers().contains_key(&clip.cell.layer))
    });
    let gone = if layer_is_gone { "layer" } else { "column" };
    let scene = (document.scene(conflict.scene)).map_or("(deleted)", |scene| scene.name());
    format!("{clip} of Switcher '{scene}', whose {gone} was removed")
}

pub fn show_conflicts_window(
    ctx: &egui::Context,
    document: &Document,
    session: &Session,
    commands: &mut CommandQueue,
) {
    let conflicts = session.conflicts();
    if conflicts.is_empty() {
        return;
    }
    egui::Window::new("Changed by both of you")
        .collapsible(true)
        .resizable(true)
        .show(ctx, |ui| {
            ui.label(
                "You and others changed these at the same time. The project kept one version of each: keep it, or use the other.",
            );
            ui.separator();
            for (id, conflict) in conflicts {
                show_conflict(ui, document, *id, conflict, commands);
                ui.separator();
            }
        });
}

fn show_conflict(
    ui: &mut egui::Ui,
    document: &Document,
    id: u64,
    conflict: &Conflict,
    commands: &mut CommandQueue,
) {
    match conflict {
        Conflict::Field(conflict) => show_field_conflict(ui, document, id, conflict, commands),
        Conflict::Cell(conflict) => show_cell_conflict(ui, document, id, conflict, commands),
        Conflict::Orphan(conflict) => show_orphan_conflict(ui, document, id, conflict, commands),
    }
}

fn show_orphan_conflict(
    ui: &mut egui::Ui,
    document: &Document,
    id: u64,
    conflict: &OrphanConflict,
    commands: &mut CommandQueue,
) {
    ui.strong(describe_orphan(document, conflict));
    ui.label(format!(
        "You or {} filled it while the other removed it. The clip shows nowhere.",
        conflict.other
    ));
    ui.horizontal(|ui| {
        let settle = |settlement| commands::conflicts::SettleOrphan { id, settlement };
        if ui.button("Move it to a free cell").clicked() {
            commands.push(settle(OrphanSettlement::Move));
        }
        if ui.button("Remove it").clicked() {
            commands.push(settle(OrphanSettlement::Remove));
        }
    });
}

fn show_cell_conflict(
    ui: &mut egui::Ui,
    document: &Document,
    id: u64,
    conflict: &CellConflict,
    commands: &mut CommandQueue,
) {
    ui.strong(describe_cell(document, conflict));
    ui.label(format!(
        "{} filled it too. The cell shows one clip.",
        conflict.other
    ));
    let name = |clip| document.name_of(clip).unwrap_or_default();
    ui.horizontal(|ui| {
        let settle = |settlement| commands::conflicts::SettleCell { id, settlement };
        let move_away = format!("Move {} to a free cell", name(conflict.hidden));
        if ui.button(move_away).clicked() {
            commands.push(settle(CellSettlement::Move));
        }
        if ui.button("Keep both").clicked() {
            commands.push(commands::conflicts::Keep { id });
        }
        if ui
            .button(format!("Remove {}", name(conflict.shown)))
            .clicked()
        {
            commands.push(settle(CellSettlement::RemoveShown));
        }
        if ui
            .button(format!("Remove {}", name(conflict.hidden)))
            .clicked()
        {
            commands.push(settle(CellSettlement::RemoveHidden));
        }
    });
}

fn show_field_conflict(
    ui: &mut egui::Ui,
    document: &Document,
    id: u64,
    conflict: &FieldConflict,
    commands: &mut CommandQueue,
) {
    ui.strong(describe(document, &conflict.field));
    let ((kept_whose, kept), (other_whose, other)) = conflict.kept_and_other();
    ui.label(format!("Kept: {kept_whose} - {kept}"));
    ui.label(format!("Other: {other_whose} - {other}"));
    ui.horizontal(|ui| {
        if ui.button("Keep").clicked() {
            commands.push(commands::conflicts::Keep { id });
        }
        let enabled = Enabled::when(
            conflict.use_other.is_some(),
            "This change can only be kept: settle it by hand if the other version matters",
        );
        if add_enabled(ui, enabled, egui::Button::new(format!("Use {other_whose}"))).clicked() {
            commands.push(commands::conflicts::UseOther { id });
        }
    });
}
