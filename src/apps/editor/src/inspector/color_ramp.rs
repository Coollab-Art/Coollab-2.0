//! The colour ramp of a `KeyframeTable` of colours: the ramp of the function its keys shape,
//! rendered by the UiNode's widget render (`editor_state::widget_renders`) in its own space -
//! mixed in Oklab, premultiplied - over the transparency checkerboard, a mark under it per key.
//! A mark is dragged along, selected to edit its colour with the Inspector's colour widget, and
//! right-clicked for its menu; a double click on the ramp adds a key there.

use super::keys::{Key, KeyEdits, read_keys};
use super::value_widgets::color_picker;
use crate::command::CommandQueue;
use crate::document::TableAt;
use crate::editor_state::{WidgetImage, WidgetRenders, WidgetRequest};
use crate::number_widget::{NumberWidget, gesture_ended};
use egui::{Color32, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use runtime::PlotView;
use slots::prelude::ColorValue;
use slots::prelude::glam::DVec2;
use slots::{DragSpeed, Interpolation};
use table::{AuthoredTable, RowId};
use utils::{Clamped, ImageSize, Result};

const BAR_HEIGHT: f32 = 24.0;
const MARK_HEIGHT: f32 = 14.0;
const MARK_HALF_WIDTH: f32 = 6.0;
/// How far from a mark a press still grabs it.
const GRAB_RADIUS: f32 = 9.0;
const CHECKER_SIZE: f32 = 6.0;

/// What the ramp keeps between frames: the marks selected, dragged, and whose menu is open.
#[derive(Clone, Copy, Default)]
struct Memory {
    selected: Option<RowId>,
    dragged: Option<RowId>,
    menu_on: Option<RowId>,
}

pub(super) fn color_ramp(
    ui: &mut Ui,
    at: &TableAt,
    table: &AuthoredTable,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) -> Result<()> {
    let keys = read_keys(table)?;
    let edits = KeyEdits { at };
    let id = egui::Id::new(("color_ramp", at));
    let mut memory: Memory = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    let arguments = arguments_of(&keys);

    let (bar, bar_response) =
        ui.allocate_exact_size(vec2(ui.available_width(), BAR_HEIGHT), Sense::click());
    let pixels_per_point = ui.ctx().pixels_per_point();
    let request = WidgetRequest {
        size: ImageSize::new_clamped((bar.width() * pixels_per_point).round() as u32, 1),
        view: PlotView {
            arguments,
            ..PlotView::default()
        },
    };
    let failure = draw_bar(ui, bar, widget_renders.show(at, request));
    let to_screen = |position: f64| {
        let along = (position - arguments.x) / (arguments.y - arguments.x);
        bar.left() + along as f32 * bar.width()
    };
    let to_position = |x: f32| {
        let along = f64::from((x - bar.left()) / bar.width());
        arguments.x + along * (arguments.y - arguments.x)
    };

    let (strip, marks_response) =
        ui.allocate_exact_size(vec2(bar.width(), MARK_HEIGHT), Sense::click_and_drag());
    draw_marks(ui, strip, &keys, &to_screen, memory.selected);
    let mark_at = |pos: Pos2| {
        (keys.iter())
            .map(|key| (key, (to_screen(key.position) - pos.x).abs()))
            .filter(|(_, distance)| *distance <= GRAB_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(key, _)| key.id)
    };

    // A press selects the mark it is on; a drag moves it along.
    if (marks_response.clicked() || marks_response.drag_started())
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
    {
        memory.selected = mark_at(origin);
        if marks_response.drag_started() {
            memory.dragged = memory.selected;
        }
    }
    if let Some(dragged) = memory.dragged
        && marks_response.dragged()
        && let Some(pointer) = marks_response.interact_pointer_pos()
        && let Some(key) = key_of(&keys, dragged)
    {
        commands.push(edits.set_position(key, to_position(pointer.x))?);
    }
    if marks_response.drag_stopped()
        && let Some(dragged) = memory.dragged.take()
        && let Some(key) = key_of(&keys, dragged)
    {
        commands.push(edits.end_entry(key));
    }
    // Its own response: a double click on the marks is two clicks on one.
    if bar_response.double_clicked()
        && let Some(pointer) = bar_response.interact_pointer_pos()
    {
        let position = to_position(pointer.x);
        let before = keys.iter().rev().find(|key| key.position <= position);
        let near = before.or(keys.first());
        let value = near.map_or_else(|| vec![1.0, 1.0, 1.0, 1.0], |key| key.value.clone());
        let interpolation = before.map_or(Interpolation::Linear, |key| key.interpolation);
        commands.push(edits.add(&keys, position, &value, interpolation)?);
    }
    menu(
        &marks_response,
        &keys,
        &edits,
        &mark_at,
        &mut memory,
        commands,
    )?;
    if let Some(failure) = failure {
        ui.colored_label(ui.visuals().warn_fg_color, failure);
    }
    if let Some(selected) = memory.selected.and_then(|selected| key_of(&keys, selected)) {
        selected_key(ui, selected, &edits, commands)?;
    } else {
        memory.selected = None;
    }
    ui.data_mut(|data| data.insert_temp(id, memory));
    Ok(())
}

/// The positions the ramp spans: 0 to 1, and any key beyond.
fn arguments_of(keys: &[Key]) -> DVec2 {
    let low = (keys.iter().map(|key| key.position)).fold(0.0, f64::min);
    let high = (keys.iter().map(|key| key.position)).fold(1.0, f64::max);
    DVec2::new(low, high)
}

fn key_of(keys: &[Key], id: RowId) -> Option<&Key> {
    keys.iter().find(|key| key.id == id)
}

/// The checkerboard, the ramp over it, and an outline; why there is no ramp, if there is none.
fn draw_bar(ui: &Ui, bar: Rect, image: WidgetImage) -> Option<String> {
    let painter = ui.painter_at(bar);
    painter.rect_filled(bar, 0.0, Color32::from_gray(200));
    let columns = (bar.width() / CHECKER_SIZE).ceil() as usize;
    let rows = (bar.height() / CHECKER_SIZE).ceil() as usize;
    for row in 0..rows {
        for column in (row % 2..columns).step_by(2) {
            let min = bar.min + vec2(column as f32, row as f32) * CHECKER_SIZE;
            let square = Rect::from_min_size(min, vec2(CHECKER_SIZE, CHECKER_SIZE));
            painter.rect_filled(square, 0.0, Color32::from_gray(150));
        }
    }
    let failure = match image {
        WidgetImage::Shown(texture) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(texture, bar, uv, Color32::WHITE);
            None
        }
        WidgetImage::Waiting => None,
        WidgetImage::Failed(error) => Some(error.to_string()),
    };
    painter.rect_stroke(
        bar,
        0.0,
        Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
        egui::StrokeKind::Outside,
    );
    failure
}

/// A triangle under the ramp per key, pointing at its position, filled with its colour.
fn draw_marks(
    ui: &Ui,
    strip: Rect,
    keys: &[Key],
    to_screen: &impl Fn(f64) -> f32,
    selected: Option<RowId>,
) {
    let painter = ui.painter_at(strip.expand(MARK_HALF_WIDTH));
    for key in keys {
        let x = to_screen(key.position);
        let is_selected = selected == Some(key.id);
        let stroke = if is_selected {
            Stroke::new(2.0, ui.visuals().strong_text_color())
        } else {
            Stroke::new(1.0, ui.visuals().weak_text_color())
        };
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(x, strip.top()),
                pos2(x - MARK_HALF_WIDTH, strip.bottom()),
                pos2(x + MARK_HALF_WIDTH, strip.bottom()),
            ],
            color32_of(&key.value),
            stroke,
        ));
    }
}

/// A key's colour as egui paints it: its cell's sRGB, straight.
fn color32_of(components: &[f64]) -> Color32 {
    let channel = |index: usize, default: f64| {
        let channel = components.get(index).copied().unwrap_or(default);
        (channel.clamped(0.0, 1.0) * 255.0).round() as u8
    };
    Color32::from_rgba_unmultiplied(
        channel(0, 0.0),
        channel(1, 0.0),
        channel(2, 0.0),
        channel(3, 1.0),
    )
}

/// The menu of the mark right-clicked: delete its key, or set how its segment goes to the next.
fn menu(
    response: &Response,
    keys: &[Key],
    edits: &KeyEdits,
    mark_at: &impl Fn(Pos2) -> Option<RowId>,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        memory.menu_on = mark_at(pointer);
    }
    let Some(key) = memory.menu_on.and_then(|id| key_of(keys, id)) else {
        memory.menu_on = None;
        return Ok(());
    };
    let mut failed = Ok(());
    response.context_menu(|ui| {
        failed = (|| -> Result<()> {
            if ui.button("Delete the key").clicked() {
                commands.push(edits.remove(key));
                ui.close();
            }
            ui.separator();
            ui.label("To the next key:");
            for (interpolation, label) in [
                (Interpolation::Constant, "Constant"),
                (Interpolation::Linear, "Linear"),
            ] {
                if ui
                    .selectable_label(key.interpolation == interpolation, label)
                    .clicked()
                {
                    commands.push(edits.set_interpolation(key, interpolation)?);
                    ui.close();
                }
            }
            Ok(())
        })();
    });
    failed
}

/// The position and the colour of the key selected, each change a `table.set_cell`, a gesture
/// one undo entry.
fn selected_key(
    ui: &mut Ui,
    key: &Key,
    edits: &KeyEdits,
    commands: &mut CommandQueue,
) -> Result<()> {
    ui.horizontal(|ui| -> Result<()> {
        ui.label("Position");
        let mut position = key.position;
        let dragged =
            ui.add(NumberWidget::new(&mut position).speed(DragSpeed::Linear { per_cm: 0.1 }));
        if dragged.changed() {
            commands.push(edits.set_position(key, position)?);
        }
        let mut color = match key.value.as_slice() {
            [r, g, b, a] => ColorValue::new(*r as f32, *g as f32, *b as f32, *a as f32),
            _ => ColorValue::new(1.0, 1.0, 1.0, 1.0),
        };
        let before = color;
        let ended = color_picker(ui, &mut color);
        if color != before {
            let components = color.channels().map(f64::from);
            commands.push(edits.set_value(key, &components)?);
        }
        if ended || gesture_ended(&dragged) {
            commands.push(edits.end_entry(key));
        }
        Ok(())
    })
    .inner
}
