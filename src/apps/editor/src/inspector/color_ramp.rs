//! The colour ramp of a `KeyframeTable` of colours: the ramp of the function its keys shape,
//! rendered by the UiNode's widget render (`editor_state::widget_renders`) in its own space -
//! mixed in Oklab, premultiplied - over the transparency checkerboard, a mark under it per key.
//! A mark is dragged along, selected to edit its colour with the Inspector's colour widget, and
//! right-clicked for its menu; a double click on the ramp adds a key there.

use super::keys::{Key, KeyEdits, interpolation_menu, key_of, read_keys, widget_size};
use super::value_widgets::color_picker;
use crate::command::CommandQueue;
use crate::document::TableAt;
use crate::editor_state::{PlotView, WidgetImage, WidgetRenders, WidgetRequest};
use crate::errors::show_error_body;
use crate::number_widget::{NumberWidget, gesture_ended};
use crate::preview::paint_checkerboard;
use egui::{Color32, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use slots::prelude::glam::DVec2;
use slots::prelude::{ColorValue, Value};
use slots::{DragSpeed, Interpolation};
use table::{AuthoredTable, RowId};
use utils::{Error, Result};

const BAR_HEIGHT: f32 = 24.0;
const MARK_HEIGHT: f32 = 14.0;
const MARK_HALF_WIDTH: f32 = 6.0;
/// How far from a mark a press still grabs it.
const GRAB_RADIUS: f32 = 9.0;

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
    let edits = KeyEdits { at, table };
    let id = egui::Id::new(("color_ramp", at));
    let mut memory: Memory = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    let span = ramp_span(&keys);

    let (bar, bar_response) =
        ui.allocate_exact_size(vec2(ui.available_width(), BAR_HEIGHT), Sense::click());
    let request = WidgetRequest {
        size: widget_size(ui, bar, Some(1)),
        view: PlotView {
            arguments: span,
            ..PlotView::default()
        },
    };
    let failure = draw_bar(ui, bar, widget_renders.show(at, request));
    let along = RampMapping { bar, span };

    let (strip, marks_response) =
        ui.allocate_exact_size(vec2(bar.width(), MARK_HEIGHT), Sense::click_and_drag());
    draw_marks(ui, strip, &keys, &along, memory.selected);
    drag_marks(
        ui,
        &marks_response,
        &keys,
        &along,
        &edits,
        &mut memory,
        commands,
    )?;
    // Its own response: a double click on the marks is two clicks on one.
    add_on_double_click(&bar_response, &keys, &along, &edits, commands)?;
    menu(
        &marks_response,
        &keys,
        &along,
        &edits,
        &mut memory,
        commands,
    )?;
    if let Some(failure) = failure {
        ui.vertical(|ui| show_error_body(ui, &failure));
    }
    if let Some(selected) = memory.selected.and_then(|selected| key_of(&keys, selected)) {
        edit_selected_key(ui, selected, &edits, commands)?;
    } else {
        memory.selected = None;
    }
    ui.data_mut(|data| data.insert_temp(id, memory));
    Ok(())
}

/// The positions the ramp spans: 0 to 1, and any key beyond.
fn ramp_span(keys: &[Key]) -> DVec2 {
    let low = (keys.iter().map(|key| key.position)).fold(0.0, f64::min);
    let high = (keys.iter().map(|key| key.position)).fold(1.0, f64::max);
    DVec2::new(low, high)
}

/// Where a position lands along the bar: the ramp's `span` over it.
struct RampMapping {
    bar: Rect,
    span: DVec2,
}

impl RampMapping {
    fn to_screen(&self, position: f64) -> f32 {
        let along = (position - self.span.x) / (self.span.y - self.span.x);
        self.bar.left() + along as f32 * self.bar.width()
    }

    fn to_position(&self, x: f32) -> f64 {
        let along = f64::from((x - self.bar.left()) / self.bar.width());
        self.span.x + along * (self.span.y - self.span.x)
    }

    /// The key whose mark is nearest `pos`, within reach.
    fn mark_at(&self, keys: &[Key], pos: Pos2) -> Option<RowId> {
        (keys.iter())
            .map(|key| (key, (self.to_screen(key.position) - pos.x).abs()))
            .filter(|(_, distance)| *distance <= GRAB_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(key, _)| key.id)
    }
}

/// The checkerboard, the ramp over it, and an outline; why there is no ramp, if there is none.
fn draw_bar(ui: &Ui, bar: Rect, image: WidgetImage) -> Option<Error> {
    paint_checkerboard(ui, bar);
    let painter = ui.painter_at(bar);
    let failure = image.paint(&painter, bar);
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
    along: &RampMapping,
    selected: Option<RowId>,
) {
    let painter = ui.painter_at(strip.expand(MARK_HALF_WIDTH));
    for key in keys {
        let x = along.to_screen(key.position);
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

/// A key's colour as egui paints it: sRGB, straight, as its cell holds it, within [0, 1]; grey
/// for a value of no colour.
fn color32_of(value: &Value) -> Color32 {
    let Value::Color(color) = value else {
        return Color32::GRAY;
    };
    let [red, green, blue, alpha] =
        (color.channels()).map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgba_unmultiplied(red, green, blue, alpha)
}

/// A press selects the mark it is on; a drag moves it along, one undo entry per drag.
fn drag_marks(
    ui: &Ui,
    response: &Response,
    keys: &[Key],
    along: &RampMapping,
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    if (response.clicked() || response.drag_started())
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
    {
        memory.selected = along.mark_at(keys, origin);
        if response.drag_started() {
            memory.dragged = memory.selected;
        }
    }
    if let Some(dragged) = memory.dragged
        && response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
        && let Some(key) = key_of(keys, dragged)
    {
        commands.push(edits.set_position(key, along.to_position(pointer.x))?);
    }
    if response.drag_stopped()
        && let Some(dragged) = memory.dragged.take()
        && let Some(key) = key_of(keys, dragged)
    {
        commands.push(edits.end_entry(key));
    }
    Ok(())
}

/// A double click on the ramp adds a key there, of the colour of the key before it - the first
/// key's before them all, white with none - its segment as that key's.
fn add_on_double_click(
    response: &Response,
    keys: &[Key],
    along: &RampMapping,
    edits: &KeyEdits,
    commands: &mut CommandQueue,
) -> Result<()> {
    if response.double_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let position = along.to_position(pointer.x);
        let before = keys.iter().rev().find(|key| key.position <= position);
        let near = before.or(keys.first());
        let value = near.map_or(Value::Color(ColorValue::new(1.0, 1.0, 1.0, 1.0)), |key| {
            key.value.clone()
        });
        let interpolation = before.map_or(Interpolation::Linear, |key| key.interpolation);
        commands.push(edits.add(position, &value, interpolation)?);
    }
    Ok(())
}

/// The menu of the mark right-clicked: delete its key, or set how its segment goes to the next.
fn menu(
    response: &Response,
    keys: &[Key],
    along: &RampMapping,
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        memory.menu_on = along.mark_at(keys, pointer);
    }
    let Some(key) = memory.menu_on.and_then(|id| key_of(keys, id)) else {
        memory.menu_on = None;
        return Ok(());
    };
    let mut outcome = Ok(());
    response.context_menu(|ui| {
        outcome = (|| -> Result<()> {
            if ui.button("Delete the key").clicked() {
                commands.push(edits.remove(key));
                ui.close();
            }
            ui.separator();
            interpolation_menu(ui, key, edits, commands)
        })();
    });
    outcome
}

/// The position and the colour of the key selected, each change a `table.set_cell`, a gesture
/// one undo entry. The colour widget edits a colour value (`ColorValue::ENCODING`), which its cell
/// holds within [0, 1] (`table::cell_text`).
fn edit_selected_key(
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
        let mut color = match key.value {
            Value::Color(color) => color,
            _ => ColorValue::new(1.0, 1.0, 1.0, 1.0),
        };
        let before = color;
        let ended = color_picker(ui, &mut color);
        if color != before {
            commands.push(edits.set_value(key, &Value::Color(color))?);
        }
        if ended || gesture_ended(&dragged) {
            commands.push(edits.end_entry(key));
        }
        Ok(())
    })
    .inner
}
