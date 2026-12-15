//! The table a UiNode holds for each of its Table inputs nothing is wired into (a Keyframes'
//! keys), edited by the widget its type calls for: the keyframe editor for the keys of a number,
//! the colour ramp for a colour's, a list of rows for any other. Every edit goes through the
//! table commands.

use super::color_ramp::color_ramp;
use super::keyframe_editor::keyframe_editor;
use crate::command::CommandQueue;
use crate::command::commands::table::{AddRow, RemoveRow, RowAt, table_at};
use crate::document::{Document, InputValues, NodeId, TableAt, input_id};
use crate::editor_state::WidgetRenders;
use crate::errors::show_error_body;
use crate::table_tab::show_cell;
use crate::widgets::help_icon;
use egui::{Align, Layout, RichText, Ui};
use egui_noodle::InputId;
use slots::{KeyframeTable, NamedTable, SlotPath};
use std::collections::BTreeSet;
use table::AuthoredTable;
use utils::Result;

/// Shows each table input of `node` nothing is wired into: how many it shows.
pub(super) fn table_inputs(
    ui: &mut Ui,
    document: &Document,
    id: NodeId,
    values: InputValues<'_>,
    wired: &BTreeSet<InputId>,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) -> usize {
    let mut shown = 0;
    for slot in values.derived().scene_inputs() {
        let Some(named) = slot.contract.slot_type().named_table() else {
            continue;
        };
        if wired.contains(&input_id(slot.contract.id.as_str())) {
            continue;
        }
        shown += 1;
        ui.separator();
        // Its label, and in the corner how to use its widget, on hover.
        ui.horizontal(|ui| {
            ui.label(RichText::new(slot.label(values.derived().dimension())).strong());
            if let Some(help) = help_of(named) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    help_icon(ui, help)
                });
            }
        });
        let at = TableAt::NodeInput {
            node: id,
            slot: SlotPath::of_slot(slot.contract.id.clone()),
        };
        let revision = document.revision();
        let shown_table = table_at(document, &at).and_then(|table| {
            table_widget(ui, &at, named, table, revision, widget_renders, commands)
        });
        if let Err(error) = shown_table {
            ui.vertical(|ui| show_error_body(ui, &error));
        }
    }
    shown
}

fn table_widget(
    ui: &mut Ui,
    at: &TableAt,
    named: NamedTable,
    table: &AuthoredTable,
    revision: u64,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) -> Result<()> {
    // The function of one number a Brick computes from these keys, drawn by the built-in Plot for
    // a scalar number's (`KeyframeTable::has_handles`), by Color Plot for a colour's.
    let NamedTable::KeyframeTable(value_type) = named;
    if KeyframeTable::has_handles(value_type) {
        keyframe_editor(ui, at, table, revision, widget_renders, commands)?;
        return Ok(());
    }
    if value_type.is_color() {
        color_ramp(ui, at, table, revision, widget_renders, commands)?;
        return Ok(());
    }
    row_editor(ui, at, table, commands);
    Ok(())
}

/// How to use the widget editing a table of `named`, if it is not plain rows.
fn help_of(named: NamedTable) -> Option<&'static str> {
    let NamedTable::KeyframeTable(value_type) = named;
    if KeyframeTable::has_handles(value_type) {
        return Some(
            "Drag a key or a handle; double-click to add a key, right-click one for its menu. Drag the background to pan, Ctrl + scroll to zoom.",
        );
    }
    value_type.is_color().then_some(
        "Click the ramp to add a key, or \"+\" to add one in the widest gap. Drag a mark to move its key, and release it well below the ramp to delete it. Click a mark to edit its colour, \"-\" to delete its key, right-click it for its menu.",
    )
}

/// The rows of `table`, each cell edited as the Table tab edits it, with a button removing the
/// row, and one adding a row last.
fn row_editor(ui: &mut Ui, at: &TableAt, table: &AuthoredTable, commands: &mut CommandQueue) {
    let columns = table.columns_by_slot_id();
    egui::Grid::new(("inspector_table_rows", at))
        .num_columns(columns.len() + 1)
        .show(ui, |ui| {
            for slot_id in columns.keys() {
                ui.label(RichText::new(slot_id.as_str()).weak());
            }
            ui.end_row();
            for (index, row) in table.rows.iter().enumerate() {
                for (slot_id, column) in &columns {
                    match AuthoredTable::cell(row, column) {
                        Ok(text) => show_cell(ui, at, index, column, slot_id, text, commands),
                        Err(error) => {
                            ui.vertical(|ui| show_error_body(ui, &error));
                        }
                    }
                }
                if ui
                    .small_button("x")
                    .on_hover_text("Remove the row")
                    .clicked()
                {
                    commands.push(RemoveRow {
                        table: at.clone(),
                        row: RowAt::Index(index),
                    });
                }
                ui.end_row();
            }
        });
    if ui.button("Add a row").clicked() {
        commands.push(AddRow {
            table: Some(at.clone()),
            ..AddRow::default()
        });
    }
}
