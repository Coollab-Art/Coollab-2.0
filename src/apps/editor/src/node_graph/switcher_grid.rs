//! A Switcher scene as the Nodes tab shows it: its grid, a row per layer, the top one on top, a
//! column per column of clips. A click on a clip has its layer select it and the Inspector show
//! it; a click on a layer's name shows the layer; Delete removes the clip or the layer selected.
//! An empty cell's "+" opens the nodes menu to fill it, and a scene dragged from the Project tab
//! fills the empty cell it is dropped on; a clip dragged moves, swapped with the clip of the cell
//! it is dropped on. Every change is a command of
//! `commands::switcher`, or `graph.set_slot_value` on a layer's values.

use super::GridSelection;
use crate::command::CommandQueue;
use crate::command::commands::controllers::Learn;
use crate::command::commands::switcher::{
    AddColumn, AddLayer, FillCell, MoveClip, MoveColumn, MoveLayer, RemoveClip, RemoveColumn,
    RemoveLayer, RenameColumn, RenameLayer, SetWhileHidden, WhileHiddenOf,
};
use crate::command::commands::{Placing, graph, nodes_menu};
use crate::command_button::command_button_with;
use crate::document::{
    Document, GridCell, HolderId, NodeId, SceneId, SwitcherSource, ValueAddress,
};
use crate::editor_state::{THUMBNAIL_SIZE, ThumbnailImage, Thumbnails};
use crate::inspector::{slot_value_widget, while_hidden_choices, while_hidden_option};
use crate::nodes_menu::paint_thumbnail;
use crate::switchers_shown::{ShownClips, SwitchersShown};
use crate::widgets::{self, Renaming, rename_in_place};
use control::{Action, ButtonAction};
use coollab_formats::{
    GridColumn, GridColumnId, LayerId, blend_input, selection_input_id, selection_value,
};
use egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Rect, Response, Role, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, vec2,
};
use slots::ArchetypePart;

/// The height of the name below a cell's thumbnail.
const NAME_HEIGHT: f32 = 18.0;
/// The width of the header of a row, left of its cells.
const LAYER_HEADER_WIDTH: f32 = 150.0;
const CORNER: CornerRadius = CornerRadius::same(4);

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
    let switcher = context.switcher;
    let columns = &switcher.settings().columns;
    let column_labels = switcher.settings().column_labels();
    egui::ScrollArea::both()
        .id_salt(("switcher_grid", context.scene))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.allocate_exact_size(vec2(LAYER_HEADER_WIDTH, 0.0), Sense::hover());
                for (index, (column, label)) in columns.iter().zip(&column_labels).enumerate() {
                    let header = (index, column, label.as_str());
                    column_header(ui, view, &mut context, header, columns.len());
                }
                if ui.button("+").on_hover_text("Add a column").clicked() {
                    context.commands.push(AddColumn {
                        scene: context.scene,
                        name: None,
                    });
                }
            });
            let layers = switcher.stacked_layers();
            let layer_count = layers.len();
            // The top layer on top: the stack drawn as it composes.
            for (index, (layer, projected)) in layers.into_iter().enumerate().rev() {
                ui.horizontal(|ui| {
                    let name = projected.name.as_str();
                    if layer_header(ui, view, &mut context, (index, layer, name), layer_count) {
                        clicked = Some(GridSelection::Layer(layer));
                    }
                    let shown = (context.switchers_shown).shown_clips_of(
                        context.document,
                        context.scene,
                        layer,
                    );
                    for (column, label) in columns.iter().zip(&column_labels) {
                        let cell = GridCell {
                            layer,
                            column: column.id,
                        };
                        let labels = (name, label.as_str());
                        if let Some(clip) = show_cell(ui, &mut context, cell, labels, shown) {
                            clicked = Some(GridSelection::Clip(clip));
                        }
                    }
                });
            }
            let add_layer = AddLayer {
                scene: context.scene,
                name: None,
            };
            let button = egui::Button::new("Add a layer");
            command_button_with(ui, context.commands, button, add_layer);
        });
    clicked
}

/// What a screen reader, and a test, call the cell `cell` of the layer named `layer`.
pub(crate) fn cell_label(layer: &str, column: &str) -> String {
    format!("{layer}, column {column}")
}

/// The header of a column called `label`: its name, a double-click renaming it, and its menu.
fn column_header(
    ui: &mut Ui,
    view: &mut GridView,
    context: &mut GridContext,
    (index, column, label): (usize, &GridColumn, &str),
    column_count: usize,
) {
    let size = vec2(THUMBNAIL_SIZE.x, ui.spacing().interact_size.y);
    let renamed = Renamed::Column(column.id);
    let name = column.name.as_deref().unwrap_or_default();
    let scene = context.scene;
    let commands = &mut *context.commands;
    ui.allocate_ui(size, |ui| {
        ui.set_min_size(size);
        if let Some(renaming) = view.rename_field(ui, renamed, name) {
            // An empty name shows its number.
            if let Renaming::Renamed(typed) = renaming {
                commands.push(RenameColumn {
                    scene,
                    column: column.id,
                    name: (!typed.is_empty()).then_some(typed),
                });
            }
            return;
        }
        let response = ui
            .add(egui::Label::new(egui::RichText::new(label).strong()).sense(Sense::click()))
            .on_hover_text("Double-click to rename; right-click for more");
        if response.double_clicked() {
            view.start_renaming(renamed, name);
        }
        widgets::context_menu(&response, |ui| {
            if ui.button("Rename").clicked() {
                view.start_renaming(renamed, name);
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
    let size = vec2(LAYER_HEADER_WIDTH, THUMBNAIL_SIZE.y + NAME_HEIGHT);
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
            match view.rename_field(ui, renamed, name) {
                // A layer always has a name.
                Some(Renaming::Renamed(typed)) if !typed.is_empty() => {
                    commands.push(RenameLayer { layer, name: typed });
                }
                Some(Renaming::Renamed(_) | Renaming::Typing | Renaming::Cancelled) => {}
                None => {
                    let response = ui
                        .add(egui::Button::selectable(
                            *selected == Some(GridSelection::Layer(layer)),
                            name,
                        ))
                        .on_hover_text("Click to see it in the Inspector, double-click to rename; right-click for more");
                    clicked = response.clicked();
                    if response.double_clicked() {
                        view.start_renaming(renamed, name);
                    }
                    widgets::context_menu(&response, |ui| {
                        if ui.button("Rename").clicked() {
                            view.start_renaming(renamed, name);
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
            let blend = document.owned_at(id, &blend_input());
            let opacity = (blend.and_then(|blend| document.placement(blend)))
                .and_then(|blend| blend.derived().interface())
                .and_then(|interface| interface.input_playing(ArchetypePart::BlendOpacity))
                .map(|input| input.contract.id.clone());
            if let (Some(blend), Some(opacity)) = (blend, opacity) {
                ui.horizontal(|ui| {
                    ui.label("Opacity");
                    slot_value_widget(ui, document, (blend.into(), &opacity), commands);
                });
            }
        });
    });
    clicked
}

impl GridView {
    /// Starts renaming `renamed`, now called `name`.
    fn start_renaming(&mut self, renamed: Renamed, name: &str) {
        self.renaming = Some((renamed, name.to_owned()));
    }

    /// While `renamed`, called `name`, is being renamed, its text field and what it came to this
    /// frame; `None` while it is not renamed.
    fn rename_field(&mut self, ui: &mut Ui, renamed: Renamed, name: &str) -> Option<Renaming> {
        let (being_renamed, typed) = self.renaming.as_mut()?;
        if *being_renamed != renamed {
            return None;
        }
        let renaming = rename_in_place(ui, typed, name, THUMBNAIL_SIZE.x);
        if renaming != Renaming::Typing {
            self.renaming = None;
        }
        Some(renaming)
    }
}

/// `graph.set_slot_value` having `layer` show the column `column`, nothing for `None`.
fn select_column(
    switcher: &SwitcherSource,
    layer: LayerId,
    column: Option<GridColumnId>,
) -> graph::SetSlotValue {
    graph::SetSlotValue {
        holder: layer.into(),
        slot: selection_input_id(),
        value: Some(selection_value(&switcher.settings().columns, column)),
    }
}

/// A cell, called `cell_label(layer_name, column_name)`: its clip's thumbnail and name, or a "+"
/// filling it. `shown` says which clips of its layer the preview shows. The clip clicked, if one
/// was.
fn show_cell(
    ui: &mut Ui,
    context: &mut GridContext,
    cell: GridCell,
    (layer_name, column_name): (&str, &str),
    shown: ShownClips,
) -> Option<NodeId> {
    let (rect, response) = ui.allocate_exact_size(
        vec2(THUMBNAIL_SIZE.x, THUMBNAIL_SIZE.y + NAME_HEIGHT),
        Sense::click_and_drag(),
    );
    response.widget_info(|| {
        WidgetInfo::labeled(Role::Button, true, cell_label(layer_name, column_name))
    });
    let painter = ui.painter_at(rect);
    let thumbnail = Rect::from_min_size(rect.min, THUMBNAIL_SIZE);
    painter.rect_filled(thumbnail, CORNER, ui.visuals().extreme_bg_color);
    let clip = context.switcher.clip_shown_in(cell);
    let clicked = match clip {
        Some(clip) => {
            paint_clip(ui, (&painter, rect), context, clip, shown, &response);
            clip_interactions(context, (clip, cell), &response)
        }
        None => {
            empty_cell_interactions(ui, (&painter, thumbnail), context, cell, &response);
            None
        }
    };
    drop_targets(ui, (&painter, rect), context, cell, &response);
    clicked
}

/// The clip `clip`, in the cell at `rect`: its thumbnail and its name, how the preview shows it
/// (`shown`) and whether the Inspector does.
fn paint_clip(
    ui: &Ui,
    (painter, rect): (&Painter, Rect),
    context: &mut GridContext,
    clip: NodeId,
    shown: ShownClips,
    response: &Response,
) {
    let visuals = ui.visuals();
    let thumbnail = Rect::from_min_size(rect.min, THUMBNAIL_SIZE);
    let name = context.document.name_of(clip).unwrap_or_default();
    let scene = (context.switcher.clips().get(&clip))
        .and_then(|projected| projected.placement.placed.scene());
    match scene.and_then(|scene| context.thumbnails.request(scene)) {
        Some(ThumbnailImage::Shown(texture)) => {
            let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(texture.texture_id, thumbnail, uv, Color32::WHITE);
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
        Some(ThumbnailImage::Waiting | ThumbnailImage::NotAGenerator) | None => {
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
        painter.rect_stroke(rect, CORNER, visuals.selection.stroke, StrokeKind::Inside);
    }
    if shown.current == Some(clip) {
        let stroke = Stroke::new(3.0, visuals.selection.bg_fill);
        painter.rect_stroke(thumbnail, CORNER, stroke, StrokeKind::Inside);
    } else if shown.outgoing == Some(clip) {
        let stroke = Stroke::new(2.0, visuals.selection.bg_fill.gamma_multiply(0.5));
        painter.rect_stroke(thumbnail, CORNER, stroke, StrokeKind::Inside);
    }
}

/// A click on the clip `clip`, in `cell`, having its layer show it; a drag moving it; its menu.
/// Whether it was clicked.
fn clip_interactions(
    context: &mut GridContext,
    (clip, cell): (NodeId, GridCell),
    response: &Response,
) -> Option<NodeId> {
    let mut clicked = None;
    if response.clicked() {
        (context.commands).push(select_column(
            context.switcher,
            cell.layer,
            Some(cell.column),
        ));
        clicked = Some(clip);
    }
    if response.drag_started() {
        response.dnd_set_drag_payload(DraggedClip(clip));
    }
    clip_menu(response, context, (clip, cell));
    clicked
}

/// The empty cell `cell`, its thumbnail at `thumbnail`: a "+" while hovered, a click opening the
/// nodes menu to fill it, and its menu.
fn empty_cell_interactions(
    ui: &Ui,
    (painter, thumbnail): (&Painter, Rect),
    context: &mut GridContext,
    cell: GridCell,
    response: &Response,
) {
    if response.hovered() {
        painter.text(
            thumbnail.center(),
            Align2::CENTER_CENTER,
            "+",
            FontId::proportional(28.0),
            ui.visuals().weak_text_color(),
        );
    }
    if response.clicked() {
        context.commands.push(nodes_menu::OpenForCell {
            scene: context.scene,
            cell,
        });
    }
    widgets::context_menu(response, |ui| map_to_a_controller(ui, context, cell));
}

/// A drop onto `cell`, at `rect`, doing what [`cell_drop`] says it does; the cell outlined while a
/// payload that may drop there hovers it.
fn drop_targets(
    ui: &Ui,
    (painter, rect): (&Painter, Rect),
    context: &mut GridContext,
    cell: GridCell,
    response: &Response,
) {
    // Not `hovered`, always false while another widget is dragged.
    if !response.contains_pointer() {
        return;
    }
    let Some(drop) = cell_drop(ui.ctx(), context, cell) else {
        return;
    };
    if !ui.input(|input| input.pointer.any_released()) {
        painter.rect_stroke(
            rect,
            CORNER,
            ui.visuals().selection.stroke,
            StrokeKind::Inside,
        );
        return;
    }
    match drop {
        CellDrop::MoveClip => {
            if let Some(dragged) = widgets::released_payload::<DraggedClip>(ui.ctx()) {
                context.commands.push(MoveClip {
                    clip: dragged.0,
                    to: cell,
                });
            }
        }
        CellDrop::Fill => {
            if let Some(placing) = widgets::released_payload::<Placing>(ui.ctx()) {
                context.commands.push(FillCell {
                    scene: context.scene,
                    cell,
                    place: (*placing).clone(),
                });
            }
        }
    }
}

/// What dropping the payload dragged onto a cell does ([`cell_drop`]).
enum CellDrop {
    /// The clip dragged moves there, swapped with the clip the cell holds.
    MoveClip,
    /// The scene of the Project tab dragged fills the empty cell (refused, with why, for a scene
    /// a cell does not hold).
    Fill,
}

/// What the payload dragged does dropped onto `cell`, `None` where it may not drop: a clip stays
/// on its own cell, and only an empty cell is filled. Peeks at the payload, which only a drop
/// takes ([`widgets::released_payload`]).
fn cell_drop(ctx: &egui::Context, context: &GridContext, cell: GridCell) -> Option<CellDrop> {
    if let Some(dragged) = egui::DragAndDrop::payload::<DraggedClip>(ctx) {
        let from = context.switcher.clips().get(&dragged.0)?.cell;
        return (from != cell).then_some(CellDrop::MoveClip);
    }
    let is_empty = context.switcher.clip_shown_in(cell).is_none();
    (egui::DragAndDrop::has_payload_of_type::<Placing>(ctx) && is_empty).then_some(CellDrop::Fill)
}

/// The menu of the clip `clip`, in `cell`: removing it, what it does while hidden, and mapping a
/// control onto showing it.
fn clip_menu(response: &Response, context: &mut GridContext, (clip, cell): (NodeId, GridCell)) {
    let while_hidden = (context.switcher.clips().get(&clip)).and_then(|clip| clip.while_hidden);
    widgets::context_menu(response, |ui| {
        if ui.button("Remove").clicked() {
            context.commands.push(RemoveClip { clip });
        }
        ui.menu_button("While hidden", |ui| {
            let default = context.switcher.settings().while_hidden;
            for (choice, label) in while_hidden_choices(default) {
                let effective = choice.unwrap_or(default);
                if while_hidden_option(ui, choice == while_hidden, label, effective).clicked() {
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
    let value = selection_value(&context.switcher.settings().columns, Some(cell.column));
    let learn = Learn {
        target: ValueAddress::Input {
            holder: cell.layer.into(),
            slot: selection_input_id(),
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
