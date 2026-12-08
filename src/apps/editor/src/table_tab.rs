//! The Table tab: the rows of the table the previewed UiNode places
//! (`table_commands::shown_table`, which the argument-less `table.*` commands
//! act on too), a widget
//! per cell picked from its column's type, and its columns, each declared
//! again from its header's menu. Every change is a `table.*` command.

use crate::command::CommandQueue;
use crate::command::commands::history;
use crate::command::commands::table as table_commands;
use crate::command_button::command_button;
use crate::document::{Document, SceneId, TableAt};
use crate::number_widget::NumberWidget;
use crate::widgets::{self, Enabled};
use compiler::particles::column_can_play;
use egui::{Button, Response, TextEdit, Ui};
use egui_extras::{Column as TableColumn, TableBuilder};
use runtime::operations::{bool_cell_text, parse_bool_cell};
use slots::{ElementRole, Role, SlotId, ValueType};
use std::str::FromStr;
use strum::IntoEnumIterator;
use table::{AuthoredTable, COLUMN_VALUE_TYPES, Column, ColumnAlpha};

pub fn show_table_tab(
    ui: &mut Ui,
    document: &Document,
    shown: Option<SceneId>,
    commands: &mut CommandQueue,
) {
    let Some(scene) = shown else {
        ui.weak("Select a table's node to edit its rows. New tables are made in the Project tab.");
        return;
    };
    match table_commands::table_of(document, scene) {
        Ok(table) => show_table(ui, scene, table, commands),
        Err(_) => {
            ui.label("Its rows are in the file it was read from.");
            command_button::<table_commands::MakeEditable>(
                ui,
                commands,
                Button::new("Edit its cells here"),
            )
            .on_hover_text(
                "Holds its rows in the project. The file it came from still offers its updates, which replace your edits.",
            );
        }
    }
}

fn show_table(ui: &mut Ui, scene: SceneId, table: &AuthoredTable, commands: &mut CommandQueue) {
    ui.horizontal(|ui| {
        command_button::<table_commands::AddRow>(ui, commands, Button::new("Add a row"));
        command_button::<table_commands::AddColumn>(ui, commands, Button::new("Add a column"));
        command_button::<table_commands::ExportCsvDialog>(
            ui,
            commands,
            Button::new("Export as CSV..."),
        );
    });
    ui.separator();
    let row_height = ui.spacing().interact_size.y;
    let slot_ids = table.slot_ids();
    egui::ScrollArea::horizontal()
        .id_salt("table_tab_scroll")
        .show(ui, |ui| {
            let mut builder = TableBuilder::new(ui)
                .id_salt(("table_tab", scene))
                .striped(true)
                // The row's remove button.
                .column(TableColumn::auto());
            for _ in &table.columns {
                builder = builder.column(TableColumn::initial(90.0).at_least(40.0).resizable(true));
            }
            builder
                .header(row_height, |mut header| {
                    header.col(|_| {});
                    for (column, slot_id) in table.columns.iter().zip(&slot_ids) {
                        header.col(|ui| show_header(ui, scene, column, slot_id, commands));
                    }
                })
                .body(|body| {
                    body.rows(row_height, table.rows.len(), |mut row| {
                        let index = row.index();
                        let Some(cells) = table.rows.get(index) else {
                            return;
                        };
                        row.col(|ui| {
                            if ui
                                .small_button("-")
                                .on_hover_text("Remove this row")
                                .clicked()
                            {
                                commands.push(table_commands::RemoveRow {
                                    table: TableAt::Scene(scene),
                                    row: table_commands::RowAt::Index(index),
                                });
                            }
                        });
                        for (column, slot_id) in table.columns.iter().zip(&slot_ids) {
                            row.col(|ui| match AuthoredTable::cell(cells, column) {
                                Ok(text) => {
                                    show_cell(
                                        ui,
                                        &TableAt::Scene(scene),
                                        index,
                                        column,
                                        slot_id,
                                        text,
                                        commands,
                                    );
                                }
                                // A ValueType no column holds: the table's scene
                                // leaves the column out, and says so.
                                Err(error) => {
                                    let why = Enabled::when(false, error.to_string());
                                    widgets::add_enabled(ui, why, egui::Label::new(""));
                                }
                            });
                        }
                    });
                });
        });
}

/// A column's header, its menu declaring it again.
fn show_header(
    ui: &mut Ui,
    scene: SceneId,
    column: &Column,
    slot_id: &SlotId,
    commands: &mut CommandQueue,
) {
    let set_column =
        |name: String, value_type: ValueType, role: Option<Role>| table_commands::SetColumn {
            scene,
            column: slot_id.clone(),
            name,
            value_type,
            // Only a colour has alpha: retyped, a column drops it.
            alpha: ColumnAlpha::for_value_type(value_type, column.alpha),
            role,
        };
    ui.menu_button(&column.name, |ui| {
        if let Some(name) = show_rename(ui, column, slot_id) {
            commands.push(set_column(name, column.value_type, column.role.clone()));
        }
        ui.separator();
        if let Some(value_type) = show_value_type_choice(ui, column) {
            commands.push(set_column(
                column.name.clone(),
                value_type,
                column.role.clone(),
            ));
        }
        ui.separator();
        if let Some(role) = show_role_choice(ui, column) {
            commands.push(set_column(column.name.clone(), column.value_type, role));
        }
        ui.separator();
        if ui.button("Remove the column").clicked() {
            commands.push(table_commands::RemoveColumn {
                scene,
                column: slot_id.clone(),
            });
            ui.close();
        }
    });
}

/// The column's pin id, and a field to rename it: the new name once asked
/// for.
fn show_rename(ui: &mut Ui, column: &Column, slot_id: &SlotId) -> Option<String> {
    ui.label(format!("Pin id: {slot_id}"))
        .on_hover_text("Its name, as a pin's id: a name another column has too gets a suffix");
    let rename_id = ui.id().with(("rename", column.id));
    let mut name = ui
        .data(|data| data.get_temp::<String>(rename_id))
        .unwrap_or_else(|| column.name.clone());
    let renamed = ui
        .horizontal(|ui| {
            let edited = ui.add(TextEdit::singleline(&mut name).desired_width(100.0));
            let can_rename = !name.trim().is_empty() && name != column.name;
            let rename = widgets::add_enabled(
                ui,
                Enabled::when(can_rename, "type a new name first"),
                Button::new("Rename"),
            );
            let entered =
                edited.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            (can_rename && (rename.clicked() || entered)).then(|| name.clone())
        })
        .inner;
    ui.data_mut(|data| data.insert_temp(rename_id, name));
    renamed
}

/// A choice of the column's ValueType: the ValueType picked, when it changed.
fn show_value_type_choice(ui: &mut Ui, column: &Column) -> Option<ValueType> {
    ui.label("Type");
    let mut picked = None;
    for value_type in COLUMN_VALUE_TYPES {
        if ui
            .radio(column.value_type == value_type, format!("{value_type:?}"))
            .clicked()
            && column.value_type != value_type
        {
            picked = Some(value_type);
        }
    }
    picked
}

/// A choice of the role the column plays in each row, among those a column
/// of its ValueType can play (`column_can_play`) and the one it plays: the
/// role picked, when it changed.
fn show_role_choice(ui: &mut Ui, column: &Column) -> Option<Option<Role>> {
    ui.label("Role in each row");
    let playable = ElementRole::iter()
        .filter(|&role| {
            column_can_play(column.value_type, role) || column.role == Some(Role::Element(role))
        })
        .map(|role| Some(Role::Element(role)));
    let mut picked = None;
    for role in std::iter::once(None).chain(playable) {
        let name = match &role {
            Some(Role::Element(element)) => element.label().to_owned(),
            Some(other) => format!("{other:?}"),
            None => "None".to_owned(),
        };
        if ui.radio(column.role == role, name).clicked() && column.role != role {
            picked = Some(role);
        }
    }
    picked
}

/// One cell, `text`: a number field for a number column whose cell reads
/// as one, a checkbox for a Bool column's, a text field otherwise. Each
/// change is a `table.set_cell`; letting go of the field ends its undo
/// entry, which the cells of its row share.
pub(crate) fn show_cell(
    ui: &mut Ui,
    table: &TableAt,
    row: usize,
    column: &Column,
    slot_id: &SlotId,
    text: &str,
    commands: &mut CommandQueue,
) {
    let set_cell = |text: String| table_commands::SetCell {
        table: table.clone(),
        row: table_commands::RowAt::Index(row),
        column: slot_id.clone(),
        text,
    };
    let (response, edited): (Response, Option<String>) = match column.value_type {
        ValueType::Number => drag_cell::<f64>(ui, text),
        ValueType::Integer => drag_cell::<i64>(ui, text),
        ValueType::Bool => bool_cell(ui, text),
        _ => text_cell(ui, text),
    };
    if let Some(text) = edited {
        commands.push(set_cell(text));
    }
    // A click ends it too: a checkbox toggled, then another of the row, are two entries.
    if response.drag_stopped() || response.lost_focus() || response.clicked() {
        // The undo entry of every value of this row, whatever the text.
        let key = set_cell(String::new()).coalesce_key();
        commands.push(history::EndEntry { key });
    }
}

/// A number widget over `text` read as a `T`, a text field when it does not
/// read as one: the edited text when it changed. `{}` writes the shortest
/// text that reads back as the same number, so a cell round-trips exactly.
fn drag_cell<T: egui::emath::Numeric + FromStr + ToString>(
    ui: &mut Ui,
    text: &str,
) -> (Response, Option<String>) {
    let Ok(mut value) = text.trim().parse::<T>() else {
        return text_cell(ui, text);
    };
    let response = ui.add(NumberWidget::new(&mut value));
    let changed = response.changed();
    (response, changed.then(|| value.to_string()))
}

/// A checkbox over `text` read as a truth value, a text field when it does
/// not read as one: the edited text when it changed.
fn bool_cell(ui: &mut Ui, text: &str) -> (Response, Option<String>) {
    let Ok(mut value) = parse_bool_cell(text) else {
        return text_cell(ui, text);
    };
    let response = ui.checkbox(&mut value, "");
    let changed = response.changed();
    (response, changed.then(|| bool_cell_text(value).to_owned()))
}

/// A text field over `text`: the edited text when it changed.
fn text_cell(ui: &mut Ui, text: &str) -> (Response, Option<String>) {
    let mut edited = text.to_owned();
    let response = ui.add(TextEdit::singleline(&mut edited).desired_width(f32::INFINITY));
    let changed = response.changed();
    (response, changed.then_some(edited))
}
