//! The Table tab: the rows of the table whose node is selected, a widget per
//! cell picked from its column's type, and its columns, each declared again
//! from its header's menu. Every change is a `table.*` command.

use crate::command::commands::history;
use crate::command::commands::table as table_commands;
use crate::command::{CoalesceKey, CommandQueue};
use crate::document::{AssetId, AuthoredNode, Document, NodeId, SceneId};
use crate::widgets::{self, Enabled};
use egui::{Button, DragValue, Response, TextEdit, Ui};
use egui_extras::{Column, TableBuilder};
use slots::{ElementRole, Role, SlotId, TypeKind};
use std::sync::Arc;
use strum::IntoEnumIterator;
use table::{ColumnDeclaration, CsvCells, TableSource};
use utils::Error;

/// The kinds a column of a CSV can be declared as.
const KINDS: [TypeKind; 3] = [TypeKind::Number, TypeKind::Integer, TypeKind::Text];

pub fn show_table_tab(
    ui: &mut Ui,
    document: &Document,
    selected: Option<NodeId>,
    commands: &mut CommandQueue,
) {
    let Some(scene) = selected.and_then(|node| table_scene(document, node)) else {
        ui.weak("Select a table's node to edit its rows. New tables are made in the Project tab.");
        return;
    };
    match table_commands::authored_table(document, scene) {
        Ok((source, text)) => match parsed(ui, document, scene, text).as_ref() {
            Ok(cells) => show_table(ui, scene, source, cells, commands),
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error.to_string());
            }
        },
        Err(_) => {
            ui.label("Its rows are in the file it was read from.");
            if ui
                .button("Edit its cells here")
                .on_hover_text(
                    "Holds its rows in the project. The file it came from still offers its updates, which replace your edits.",
                )
                .clicked()
            {
                commands.push(table_commands::MakeEditable { scene });
            }
        }
    }
}

/// The table scene `node` places, if it places one.
fn table_scene(document: &Document, node: NodeId) -> Option<SceneId> {
    let AuthoredNode::Scene(placed) = document.node(node)?.payload.authored();
    table_commands::table_of(document, placed.scene).ok()?;
    Some(placed.scene)
}

/// `text` parsed, again only when the document changed since.
fn parsed(
    ui: &Ui,
    document: &Document,
    scene: SceneId,
    text: &str,
) -> Arc<std::result::Result<CsvCells, Error>> {
    type Parsed = (u64, Arc<std::result::Result<CsvCells, Error>>);
    let id = egui::Id::new("table_tab_cells").with(scene);
    if let Some((revision, cells)) = ui.data(|data| data.get_temp::<Parsed>(id))
        && revision == document.revision()
    {
        return cells;
    }
    let cells = Arc::new(CsvCells::parse(text.as_bytes()));
    ui.data_mut(|data| data.insert_temp::<Parsed>(id, (document.revision(), cells.clone())));
    cells
}

fn show_table(
    ui: &mut Ui,
    scene: SceneId,
    source: &TableSource<AssetId>,
    cells: &CsvCells,
    commands: &mut CommandQueue,
) {
    ui.horizontal(|ui| {
        if ui.button("Add a row").clicked() {
            commands.push(table_commands::AddRow { scene, at: None });
        }
        if ui.button("Add a column").clicked() {
            let taken: Vec<SlotId> = source
                .columns
                .iter()
                .map(|column| column.id.clone())
                .collect();
            if let Some(column) = SlotId::normalized_distinct(["column"], &taken).pop() {
                commands.push(table_commands::AddColumn {
                    scene,
                    column,
                    kind: TypeKind::Number,
                });
            }
        }
    });
    ui.separator();
    let row_height = ui.spacing().interact_size.y;
    egui::ScrollArea::horizontal()
        .id_salt("table_tab_scroll")
        .show(ui, |ui| {
            let mut builder = TableBuilder::new(ui)
                .id_salt(("table_tab", scene))
                .striped(true)
                // The row's remove button.
                .column(Column::auto());
            for _ in &source.columns {
                builder = builder.column(Column::initial(90.0).at_least(40.0).resizable(true));
            }
            builder
                .header(row_height, |mut header| {
                    header.col(|_| {});
                    for column in &source.columns {
                        header.col(|ui| show_header(ui, scene, source, column, commands));
                    }
                })
                .body(|body| {
                    body.rows(row_height, cells.rows().len(), |mut row| {
                        let index = row.index();
                        row.col(|ui| {
                            if ui
                                .small_button("-")
                                .on_hover_text("Remove this row")
                                .clicked()
                            {
                                commands.push(table_commands::RemoveRow { scene, row: index });
                            }
                        });
                        for column in &source.columns {
                            row.col(|ui| {
                                show_cell(ui, scene, index, column, cells, commands);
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
    source: &TableSource<AssetId>,
    column: &ColumnDeclaration,
    commands: &mut CommandQueue,
) {
    let title = column
        .label
        .clone()
        .unwrap_or_else(|| column.id.to_string());
    let set = |id: SlotId, kind: TypeKind, role: Option<Role>| table_commands::SetColumn {
        scene,
        column: column.id.clone(),
        id,
        kind,
        role,
    };
    ui.menu_button(title, |ui| {
        ui.label(format!("Id: {}", column.id));
        let rename_id = ui.id().with(("rename", &column.id));
        let mut name = ui
            .data(|data| data.get_temp::<String>(rename_id))
            .unwrap_or_else(|| column.id.to_string());
        ui.horizontal(|ui| {
            let edited = ui.add(TextEdit::singleline(&mut name).desired_width(100.0));
            let new_id = SlotId::normalized_from(&name);
            let is_taken = source.columns.iter().any(|other| other.id == new_id);
            let can_rename = new_id != column.id && !is_taken;
            let why_not = match is_taken {
                true => "another column has this id",
                false => "type a new id first",
            };
            let rename = widgets::add_enabled(
                ui,
                Enabled::when(can_rename, why_not),
                Button::new("Rename"),
            );
            let entered =
                edited.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if can_rename && (rename.clicked() || entered) {
                commands.push(set(new_id, column.kind, column.role.clone()));
            }
        });
        ui.data_mut(|data| data.insert_temp(rename_id, name));
        ui.separator();
        ui.label("Type");
        for kind in KINDS {
            if ui.radio(column.kind == kind, format!("{kind:?}")).clicked() && column.kind != kind {
                commands.push(set(column.id.clone(), kind, column.role.clone()));
            }
        }
        ui.separator();
        ui.label("Role in each row");
        let roles =
            std::iter::once(None).chain(ElementRole::iter().map(|role| Some(Role::Element(role))));
        for role in roles {
            let name = match &role {
                Some(Role::Element(element)) => format!("{element:?}"),
                Some(other) => format!("{other:?}"),
                None => "None".to_owned(),
            };
            if ui.radio(column.role == role, name).clicked() && column.role != role {
                commands.push(set(column.id.clone(), column.kind, role));
            }
        }
        ui.separator();
        if ui.button("Remove the column").clicked() {
            commands.push(table_commands::RemoveColumn {
                scene,
                column: column.id.clone(),
            });
            ui.close();
        }
    });
}

/// One cell: a number field for a number column whose cell reads as one, a
/// text field otherwise. Each change is a `table.set_cell`; letting go of the
/// field ends its undo entry.
fn show_cell(
    ui: &mut Ui,
    scene: SceneId,
    row: usize,
    column: &ColumnDeclaration,
    cells: &CsvCells,
    commands: &mut CommandQueue,
) {
    let Some(text) = cells.cell(row, &column.id) else {
        ui.weak("missing").on_hover_text(format!(
            "The CSV has no column `{}`: declare the column again, or remove it",
            column.id
        ));
        return;
    };
    let set_cell = |text: String| table_commands::SetCell {
        scene,
        row,
        column: column.id.clone(),
        text,
    };
    let (response, edited): (Response, Option<String>) = match column.kind {
        TypeKind::Number => match text.parse::<f64>() {
            Ok(mut value) => {
                let response = ui.add(DragValue::new(&mut value).speed(0.01));
                // `{}` writes the shortest text that reads back as the same
                // number, so a cell round-trips exactly.
                (
                    response.clone(),
                    response.changed().then(|| value.to_string()),
                )
            }
            Err(_) => text_cell(ui, text),
        },
        TypeKind::Integer => match text.parse::<i64>() {
            Ok(mut value) => {
                let response = ui.add(DragValue::new(&mut value));
                (
                    response.clone(),
                    response.changed().then(|| value.to_string()),
                )
            }
            Err(_) => text_cell(ui, text),
        },
        _ => text_cell(ui, text),
    };
    if let Some(text) = edited {
        commands.push(set_cell(text));
    }
    if response.drag_stopped() || response.lost_focus() {
        commands.push(history::EndEntry {
            key: CoalesceKey::TableCell {
                scene,
                row,
                column: column.id.to_string(),
            },
        });
    }
}

/// A text field over `text`: the edited text when it changed.
fn text_cell(ui: &mut Ui, text: &str) -> (Response, Option<String>) {
    let mut edited = text.to_owned();
    let response = ui.add(TextEdit::singleline(&mut edited).desired_width(f32::INFINITY));
    let changed = response.changed();
    (response, changed.then_some(edited))
}
