//! A Switcher scene as the Nodes tab shows it: its grid, a row per layer, the top one on top, a
//! column per column of clips. A click on a clip has its layer select it and the Inspector show
//! it; a click on a layer's name shows the layer; Delete removes the clip or the layer selected.
//! An empty cell's "+" opens the nodes menu to fill it, and a scene dragged from the Project tab
//! fills the cell it is dropped on; a clip dragged moves. Every change is a command of
//! `commands::switcher`, or `graph.set_slot_value` on a layer's values.

use crate::command::CommandQueue;
use crate::command::commands::controllers::Learn;
use crate::command::commands::switcher::{
    AddColumn, AddLayer, FillCell, MoveClip, MoveColumn, MoveLayer, RemoveClip, RemoveColumn,
    RemoveLayer, RenameColumn, RenameLayer, SetWhileHidden, WhileHiddenOf,
};
use crate::command::commands::{Placing, graph, nodes_menu};
use crate::command_button::command_button_with;
use super::GridSelection;
use crate::document::{
    Document, GridCell, HolderId, NodeId, SceneId, SwitcherSource, ValueAddress,
};
use crate::editor_state::{ThumbnailImage, Thumbnails};
use crate::inspector::slot_value_widget;
use crate::nodes_menu::paint_thumbnail;
use crate::switchers_shown::{ShownClips, SwitchersShown};
use crate::widgets;
use control::{Action, ButtonAction};
use coollab_formats::{
    GridColumn, GridColumnId, LayerId, SELECTION_INPUT, blend_input, selection_options,
};
use egui::{
    Align2, Color32, CornerRadius, FontId, Rect, Role, Sense, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, vec2,
};
use runtime::operations::prelude::WhileHidden;
use slots::SlotId;
use slots::prelude::{EnumValue, Value};
use strum::IntoEnumIterator;

/// The size of a cell's thumbnail.
const THUMBNAIL: Vec2 = vec2(128.0, 72.0);
/// The height of the name below a cell's thumbnail.
const NAME_HEIGHT: f32 = 18.0;
/// The width of the header of a row, left of its cells.
const LAYER_HEADER_WIDTH: f32 = 150.0;

/// What the grid remembers between frames: the name being typed, if one is.
#[derive(Default)]
pub(super) struct GridView {
    renaming: Option<(Renamed, String)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Renamed {
    Layer(LayerId),
    Column(GridColumnId),
}

/// A clip being dragged to another cell.
struct DraggedClip(NodeId);

/// What the grid shows, and where the user's changes go.
pub(super) struct GridContext<'a> {
    pub document: &'a Document,
    pub scene: SceneId,
    pub switcher: &'a SwitcherSource,
    pub switchers_shown: &'a SwitchersShown,
    pub thumbnails: &'a mut Thumbnails,
    /// What the Inspector shows: a clip or a layer, highlighted.
    pub selected: Option<GridSelection>,
    pub commands: &'a mut CommandQueue,
}

/// Draws the grid of the Switcher `context.scene`; the clip or the layer clicked, to show in the
/// Inspector.
pub(super) fn show(
    ui: &mut Ui,
    view: &mut GridView,
    mut context: GridContext,
) -> Option<GridSelection> {
    let mut clicked = None;
    egui::ScrollArea::both()
        .id_salt(("switcher_grid", context.scene))
        .show(ui, |ui| {
            let columns = context.switcher.settings().columns.clone();
            ui.horizontal(|ui| {
                ui.allocate_exact_size(vec2(LAYER_HEADER_WIDTH, 0.0), Sense::hover());
                for (index, column) in columns.iter().enumerate() {
                    column_header(ui, view, &mut context, (index, column), columns.len());
                }
                if ui.button("+").on_hover_text("Add a column").clicked() {
                    context.commands.push(AddColumn {
                        scene: context.scene,
                        name: None,
                    });
                }
            });
            let layers = context.switcher.stacked_layers();
            let layer_count = layers.len();
            // The top layer on top: the stack drawn as it composes.
            for (index, (layer, projected)) in layers.into_iter().enumerate().rev() {
                ui.horizontal(|ui| {
                    let name = projected.name.clone();
                    if layer_header(ui, view, &mut context, (index, layer, &name), layer_count) {
                        clicked = Some(GridSelection::Layer(layer));
                    }
                    let shown =
                        (context.switchers_shown).clips_of(context.document, context.scene, layer);
                    for column in &columns {
                        let cell = GridCell {
                            layer,
                            column: column.id,
                        };
                        let labels = (name.as_str(), column_name(&columns, column.id));
                        if let Some(clip) = show_cell(ui, &mut context, cell, labels, shown) {
                            clicked = Some(GridSelection::Clip(clip));
                        }
                    }
                });
            }
            if ui.button("Add a layer").clicked() {
                context.commands.push(AddLayer {
                    scene: context.scene,
                    name: None,
                });
            }
        });
    clicked
}

/// What a column is called: its name, else its place from 1.
pub(crate) fn column_name(columns: &[GridColumn], column: GridColumnId) -> String {
    let index = columns.iter().position(|it| it.id == column).unwrap_or(0);
    (columns.get(index))
        .and_then(|column| column.name.clone())
        .unwrap_or_else(|| (index + 1).to_string())
}

/// What a screen reader, and a test, call the cell `cell` of the layer named `layer`.
pub(crate) fn cell_label(layer: &str, column: &str) -> String {
    format!("{layer}, column {column}")
}

/// The header of a column: its name, a double-click renaming it, and its menu.
fn column_header(
    ui: &mut Ui,
    view: &mut GridView,
    context: &mut GridContext,
    (index, column): (usize, &GridColumn),
    column_count: usize,
) {
    let size = vec2(THUMBNAIL.x, ui.spacing().interact_size.y);
    let renamed = Renamed::Column(column.id);
    let name = column_name(&context.switcher.settings().columns, column.id);
    let scene = context.scene;
    let commands = &mut *context.commands;
    ui.allocate_ui(size, |ui| {
        ui.set_min_size(size);
        if let Some(typed) = renaming(ui, view, renamed) {
            if let Some(typed) = typed {
                let name = (!typed.trim().is_empty()).then_some(typed);
                commands.push(RenameColumn {
                    scene,
                    column: column.id,
                    name,
                });
            }
            return;
        }
        let response = ui
            .add(egui::Label::new(egui::RichText::new(&name).strong()).sense(Sense::click()))
            .on_hover_text("Double-click to rename; right-click for more");
        if response.double_clicked() {
            view.renaming = Some((renamed, column.name.clone().unwrap_or_default()));
        }
        widgets::context_menu(&response, |ui| {
            if ui.button("Rename").clicked() {
                view.renaming = Some((renamed, column.name.clone().unwrap_or_default()));
            }
            if index > 0 && ui.button("Move left").clicked() {
                commands.push(MoveColumn {
                    scene,
                    column: column.id,
                    to: index - 1,
                });
            }
            if index + 1 < column_count && ui.button("Move right").clicked() {
                commands.push(MoveColumn {
                    scene,
                    column: column.id,
                    to: index + 1,
                });
            }
            if ui.button("Remove").clicked() {
                commands.push(RemoveColumn {
                    scene,
                    column: column.id,
                });
            }
        });
    });
}

/// The header of a layer's row: its name, a click showing it in the Inspector, a double-click
/// renaming it, and its menu; the button emptying it, and its blend's opacity. Whether its name
/// was clicked.
fn layer_header(
    ui: &mut Ui,
    view: &mut GridView,
    context: &mut GridContext,
    (index, layer, name): (usize, LayerId, &str),
    layer_count: usize,
) -> bool {
    let id = HolderId::Layer(layer);
    let renamed = Renamed::Layer(layer);
    let size = vec2(LAYER_HEADER_WIDTH, THUMBNAIL.y + NAME_HEIGHT);
    let mut clicked = false;
    let GridContext {
        document,
        switcher,
        selected,
        commands,
        ..
    } = context;
    ui.allocate_ui(size, |ui| {
        ui.set_min_size(size);
        ui.set_max_width(LAYER_HEADER_WIDTH);
        ui.vertical(|ui| {
            match renaming(ui, view, renamed) {
                Some(Some(typed)) => commands.push(RenameLayer { layer, name: typed }),
                Some(None) => {}
                None => {
                    let response = ui
                        .add(egui::Button::selectable(
                            *selected == Some(GridSelection::Layer(layer)),
                            name,
                        ))
                        .on_hover_text("Click to see it in the Inspector, double-click to rename; right-click for more");
                    clicked = response.clicked();
                    if response.double_clicked() {
                        view.renaming = Some((renamed, name.to_owned()));
                    }
                    widgets::context_menu(&response, |ui| {
                        if ui.button("Rename").clicked() {
                            view.renaming = Some((renamed, name.to_owned()));
                        }
                        if index + 1 < layer_count && ui.button("Move up").clicked() {
                            commands.push(MoveLayer { layer, to: index + 1 });
                        }
                        if index > 0 && ui.button("Move down").clicked() {
                            commands.push(MoveLayer { layer, to: index - 1 });
                        }
                        if ui.button("Remove").clicked() {
                            commands.push(RemoveLayer { layer });
                        }
                    });
                }
            }
            if ui
                .button("Clear")
                .on_hover_text("Shows nothing on this layer")
                .clicked()
            {
                commands.push(select_column(switcher, layer, None));
            }
            if let Some(blend) = document.owned_at(id, &blend_input()) {
                ui.horizontal(|ui| {
                    ui.label("Opacity");
                    slot_value_widget(ui, document, (blend.into(), &opacity_input()), commands);
                });
            }
        });
    });
    clicked
}

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
fn opacity_input() -> SlotId {
    // The input every Blend of the library takes its opacity by.
    SlotId::new("opacity").unwrap()
}

/// While `renamed` is being renamed, its text field: `Some` of the name typed once it is
/// confirmed, `Some(None)` while it is typed or once cancelled; `None` while it is not renamed.
fn renaming(ui: &mut Ui, view: &mut GridView, renamed: Renamed) -> Option<Option<String>> {
    let (being_renamed, text) = view.renaming.as_mut()?;
    if *being_renamed != renamed {
        return None;
    }
    let response = ui.add(egui::TextEdit::singleline(text).desired_width(THUMBNAIL.x));
    response.request_focus();
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        view.renaming = None;
        return Some(None);
    }
    if response.lost_focus() {
        let typed = view.renaming.take().map(|(_, text)| text);
        return Some(typed);
    }
    Some(None)
}

/// `graph.set_slot_value` having `layer` show the column `column`, nothing for `None`.
fn select_column(
    switcher: &SwitcherSource,
    layer: LayerId,
    column: Option<GridColumnId>,
) -> graph::SetSlotValue {
    graph::SetSlotValue {
        holder: layer.into(),
        slot: selection_input(),
        value: selection_value(&switcher.settings().columns, column),
    }
}

/// The value of a layer's selection showing `column`, nothing for `None`; `None` for a column it
/// has not.
pub(crate) fn selection_value(
    columns: &[GridColumn],
    column: Option<GridColumnId>,
) -> Option<Value> {
    // The options list "nothing" first, then each column in order.
    let index = match column {
        Some(column) => columns.iter().position(|it| it.id == column)? + 1,
        None => 0,
    };
    let options = selection_options(columns);
    Some(Value::Enum(EnumValue::from_option(options.get(index)?)))
}

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
fn selection_input() -> SlotId {
    SlotId::new(SELECTION_INPUT).unwrap()
}

/// A cell: its clip's thumbnail and name, or a "+" filling it. `shown` says which clips of its
/// layer the preview shows. The clip clicked, if one was.
fn show_cell(
    ui: &mut Ui,
    context: &mut GridContext,
    cell: GridCell,
    (layer_name, column_name): (&str, String),
    shown: ShownClips,
) -> Option<NodeId> {
    let (rect, response) = ui.allocate_exact_size(
        vec2(THUMBNAIL.x, THUMBNAIL.y + NAME_HEIGHT),
        Sense::click_and_drag(),
    );
    let label = cell_label(layer_name, &column_name);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let clip = context.switcher.clips_in(cell).next();
    let visuals = ui.visuals().clone();
    let painter = ui.painter_at(rect);
    let thumbnail = Rect::from_min_size(rect.min, THUMBNAIL);
    let corner = CornerRadius::same(4);
    painter.rect_filled(thumbnail, corner, visuals.extreme_bg_color);
    let mut clicked = None;
    match clip {
        Some(clip) => {
            let name = context.document.name_of(clip).unwrap_or_default();
            let scene = context
                .switcher
                .clips()
                .get(&clip)
                .and_then(|projected| projected.placement.placed.scene());
            match scene.map(|scene| context.thumbnails.show(scene)) {
                Some(ThumbnailImage::Shown(texture)) => {
                    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    painter.image(texture, thumbnail, uv, Color32::WHITE);
                }
                Some(ThumbnailImage::Failed(error)) => {
                    paint_thumbnail(ui, thumbnail, &name);
                    painter.text(
                        thumbnail.right_top() + vec2(-4.0, 4.0),
                        Align2::RIGHT_TOP,
                        "!",
                        FontId::proportional(16.0),
                        visuals.error_fg_color,
                    );
                    response.clone().on_hover_text(error.to_string());
                }
                Some(ThumbnailImage::Waiting | ThumbnailImage::None) | None => {
                    paint_thumbnail(ui, thumbnail, &name);
                }
            }
            painter.text(
                egui::pos2(rect.center().x, thumbnail.bottom() + NAME_HEIGHT / 2.0),
                Align2::CENTER_CENTER,
                &name,
                FontId::proportional(12.0),
                visuals.text_color(),
            );
            if context.selected == Some(GridSelection::Clip(clip)) {
                painter.rect_stroke(rect, corner, visuals.selection.stroke, StrokeKind::Inside);
            }
            if shown.current == Some(clip) {
                let stroke = Stroke::new(3.0, visuals.selection.bg_fill);
                painter.rect_stroke(thumbnail, corner, stroke, StrokeKind::Inside);
            } else if shown.outgoing == Some(clip) {
                let stroke = Stroke::new(2.0, visuals.selection.bg_fill.gamma_multiply(0.5));
                painter.rect_stroke(thumbnail, corner, stroke, StrokeKind::Inside);
            }
            if response.clicked() {
                context.commands.push(select_column(
                    context.switcher,
                    cell.layer,
                    Some(cell.column),
                ));
                clicked = Some(clip);
            }
            if response.drag_started() {
                response.dnd_set_drag_payload(DraggedClip(clip));
            }
            clip_menu(&response, context, (clip, cell));
        }
        None => {
            if response.hovered() {
                painter.text(
                    thumbnail.center(),
                    Align2::CENTER_CENTER,
                    "+",
                    FontId::proportional(28.0),
                    visuals.weak_text_color(),
                );
            }
            if response.clicked() {
                context.commands.push(nodes_menu::OpenForCell {
                    scene: context.scene,
                    cell,
                });
            }
            if let Some(placing) = response.dnd_release_payload::<Placing>()
                && let Placing::Scene(place) = (*placing).clone()
            {
                context.commands.push(FillCell {
                    scene: context.scene,
                    cell,
                    place,
                });
            }
            widgets::context_menu(&response, |ui| map_to_a_controller(ui, context, cell));
        }
    }
    if let Some(dragged) = response.dnd_release_payload::<DraggedClip>()
        && clip.is_none()
    {
        context.commands.push(MoveClip {
            clip: dragged.0,
            to: cell,
        });
    }
    if response.dnd_hover_payload::<DraggedClip>().is_some()
        || response.dnd_hover_payload::<Placing>().is_some()
    {
        painter.rect_stroke(rect, corner, visuals.selection.stroke, StrokeKind::Inside);
    }
    clicked
}

/// The menu of the clip `clip`, in `cell`: removing it, what it does while hidden, and mapping a
/// control onto showing it.
fn clip_menu(
    response: &egui::Response,
    context: &mut GridContext,
    (clip, cell): (NodeId, GridCell),
) {
    let while_hidden = (context.switcher.clips().get(&clip)).and_then(|clip| clip.while_hidden);
    widgets::context_menu(response, |ui| {
        if ui.button("Remove").clicked() {
            context.commands.push(RemoveClip { clip });
        }
        ui.menu_button("While hidden", |ui| {
            let default = context.switcher.settings().while_hidden;
            let choices = std::iter::once(None).chain(WhileHidden::iter().map(Some));
            for choice in choices {
                let label = choice.map_or_else(
                    || format!("The Switcher's ({})", default.label()),
                    |choice| choice.label().to_owned(),
                );
                if ui.selectable_label(choice == while_hidden, label).clicked() {
                    context.commands.push(SetWhileHidden {
                        of: WhileHiddenOf::Clip {
                            clip,
                            while_hidden: choice,
                        },
                    });
                }
            }
        });
        map_to_a_controller(ui, context, cell);
    });
}

/// The button learning a control whose press has the layer of `cell` show its column.
fn map_to_a_controller(ui: &mut Ui, context: &mut GridContext, cell: GridCell) {
    let Some(value) = selection_value(&context.switcher.settings().columns, Some(cell.column))
    else {
        return;
    };
    let learn = Learn {
        target: ValueAddress::Input {
            holder: cell.layer.into(),
            slot: selection_input(),
        },
        action: Some(Action::Button(ButtonAction::Set(value))),
    };
    command_button_with(
        ui,
        context.commands,
        egui::Button::new("Map to a controller"),
        learn,
    )
    .on_hover_text("Move a control next: pressing it shows this cell on its layer.");
}
