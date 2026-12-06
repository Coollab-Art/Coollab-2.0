//! The keyframe editor of a `KeyframeTable` of a number: its keys and their Bezier handles drawn
//! over the plot of the function they shape, rendered by the UiNode's widget render
//! (`editor_state::widget_renders`). Keys and handles are dragged freely, a double click adds a key
//! where it is, and a right click on a key opens its menu. Dragging the background pans the view
//! along the positions, Ctrl + scroll zooms it; the view's values span the keys and their handles.

use super::keys::{Key, KeyEdits, interpolation_menu, key_of, read_keys, widget_size};
use crate::command::CommandQueue;
use crate::document::TableAt;
use crate::editor_state::{PlotView, WidgetRenders, WidgetRequest};
use crate::errors::show_error_body;
use egui::{Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use slots::prelude::glam::DVec2;
use slots::prelude::{NumberValue, Value};
use slots::{Interpolation, KeyframeTable};
use table::{AuthoredTable, RowId};
use utils::Result;

const HEIGHT: f32 = 140.0;
const KEY_RADIUS: f32 = 5.0;
const HANDLE_RADIUS: f32 = 3.5;
/// How far from a key or a handle a press still grabs it.
const GRAB_RADIUS: f32 = 8.0;

/// What the editor keeps between frames.
#[derive(Clone, Copy, Default)]
struct Memory {
    /// The positions shown, once panned or zoomed: until then, those of the keys.
    arguments: Option<DVec2>,
    drag: Option<Drag>,
    /// The key whose menu is open.
    menu_on: Option<RowId>,
}

#[derive(Clone, Copy)]
struct Drag {
    grabbed: Grabbed,
    /// The values shown when it started, kept while it lasts: the view following the key
    /// dragged would run away from the pointer.
    values: DVec2,
}

#[derive(Clone, Copy, PartialEq)]
enum Grabbed {
    Key(RowId),
    LeftHandle(RowId),
    RightHandle(RowId),
    Background,
}

pub(super) fn keyframe_editor(
    ui: &mut Ui,
    at: &TableAt,
    table: &AuthoredTable,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) -> Result<()> {
    let keys = read_keys(table)?;
    let edits = KeyEdits { at, table };
    let id = egui::Id::new(("keyframe_editor", at));
    let mut memory: Memory = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click_and_drag());
    let view = PlotView {
        arguments: memory.arguments.unwrap_or_else(|| padded_positions(&keys)),
        values: (memory.drag.map(|drag| drag.values)).unwrap_or_else(|| values_of(&keys)),
    };
    let mapping = PlotMapping { rect, view };

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    let request = WidgetRequest {
        size: widget_size(ui, rect, None),
        view,
    };
    let failure = widget_renders.show(at, request).paint(&painter, rect);
    draw_keys(ui, &mapping, &keys, memory.drag.map(|drag| drag.grabbed));

    drag(
        ui,
        &response,
        &mapping,
        &keys,
        &edits,
        &mut memory,
        commands,
    )?;
    add_on_double_click(&response, &mapping, &keys, &edits, commands)?;
    zoom(ui, &response, &mapping, &mut memory);
    menu(&response, &mapping, &keys, &edits, &mut memory, commands)?;
    ui.data_mut(|data| data.insert_temp(id, memory));
    if let Some(failure) = failure {
        ui.vertical(|ui| show_error_body(ui, &failure));
    }
    Ok(())
}

/// Where a plot's data lands on the screen: its view over `rect`.
struct PlotMapping {
    rect: Rect,
    view: PlotView,
}

impl PlotMapping {
    fn to_screen(&self, point: DVec2) -> Pos2 {
        let (arguments, values) = (self.view.arguments, self.view.values);
        let x = (point.x - arguments.x) / (arguments.y - arguments.x);
        let y = (values.y - point.y) / (values.y - values.x);
        pos2(
            self.rect.left() + x as f32 * self.rect.width(),
            self.rect.top() + y as f32 * self.rect.height(),
        )
    }

    fn to_data(&self, pos: Pos2) -> DVec2 {
        let (arguments, values) = (self.view.arguments, self.view.values);
        let x = f64::from((pos.x - self.rect.left()) / self.rect.width());
        let y = f64::from((pos.y - self.rect.top()) / self.rect.height());
        DVec2::new(
            arguments.x + x * (arguments.y - arguments.x),
            values.y - y * (values.y - values.x),
        )
    }

    /// The positions one point of the screen spans.
    fn arguments_per_point(&self) -> f64 {
        (self.view.arguments.y - self.view.arguments.x) / f64::from(self.rect.width())
    }
}

/// The positions of the keys, with a margin: 0 to 1 with none.
fn padded_positions(keys: &[Key]) -> DVec2 {
    padded(keys.iter().map(|key| key.position), 0.05).unwrap_or(DVec2::new(0.0, 1.0))
}

/// The values of the keys and the ends of their handles, with a margin: -0.1 to 1.1 with none.
fn values_of(keys: &[Key]) -> DVec2 {
    let values = keys.iter().flat_map(|key| {
        [
            key.scalar(),
            key.scalar() + key.left_handle.y,
            key.scalar() + key.right_handle.y,
        ]
    });
    padded(values, 0.15).unwrap_or(DVec2::new(-0.1, 1.1))
}

/// The range of `numbers`, widened by `margin` of it on each side - by half a unit for a range
/// of one number; `None` for no number.
fn padded(numbers: impl Iterator<Item = f64>, margin: f64) -> Option<DVec2> {
    let (low, high) = numbers.filter(|number| number.is_finite()).fold(
        None,
        |range: Option<(f64, f64)>, number| {
            Some(range.map_or((number, number), |(low, high)| {
                (low.min(number), high.max(number))
            }))
        },
    )?;
    let span = high - low;
    if span < 1e-9 {
        return Some(DVec2::new(low - 0.5, high + 0.5));
    }
    Some(DVec2::new(low - span * margin, high + span * margin))
}

/// The handles of `keys` shown: a key's right one when its segment is a Bezier curve, its left
/// one when the segment before it is; each with its key's point, and where it ends.
fn shown_handles(keys: &[Key]) -> Vec<(Grabbed, DVec2, DVec2)> {
    let mut handles = Vec::new();
    for pair in keys.windows(2) {
        let [key, next] = pair else {
            continue;
        };
        if key.interpolation == Interpolation::Bezier {
            let (point, next_point) = (key.point(), next.point());
            handles.push((
                Grabbed::RightHandle(key.id),
                point,
                point + key.right_handle,
            ));
            handles.push((
                Grabbed::LeftHandle(next.id),
                next_point,
                next_point + next.left_handle,
            ));
        }
    }
    handles
}

fn draw_keys(ui: &Ui, mapping: &PlotMapping, keys: &[Key], grabbed: Option<Grabbed>) {
    let painter = ui.painter_at(mapping.rect);
    let visuals = ui.visuals();
    let handle_color = visuals.weak_text_color();
    for (_, point, end) in shown_handles(keys) {
        let (from, to) = (mapping.to_screen(point), mapping.to_screen(end));
        painter.line_segment([from, to], Stroke::new(1.0, handle_color));
        painter.circle_filled(to, HANDLE_RADIUS, handle_color);
    }
    for key in keys {
        let is_grabbed = grabbed == Some(Grabbed::Key(key.id));
        let fill = if is_grabbed {
            visuals.selection.bg_fill
        } else {
            visuals.strong_text_color()
        };
        let center = mapping.to_screen(key.point());
        painter.circle(
            center,
            KEY_RADIUS,
            fill,
            Stroke::new(1.0, visuals.extreme_bg_color),
        );
    }
}

/// What a press at `pos` grabs: the nearest key or handle within reach - keys first - else the
/// background.
fn grabbed_at(mapping: &PlotMapping, keys: &[Key], pos: Pos2) -> Grabbed {
    let nearest = |candidates: Vec<(Grabbed, DVec2)>| {
        (candidates.into_iter())
            .map(|(grabbed, point)| (grabbed, mapping.to_screen(point).distance(pos)))
            .filter(|(_, distance)| *distance <= GRAB_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(grabbed, _)| grabbed)
    };
    let keys_at = (keys.iter())
        .map(|key| (Grabbed::Key(key.id), key.point()))
        .collect();
    let handles_at = (shown_handles(keys).into_iter())
        .map(|(grabbed, _, end)| (grabbed, end))
        .collect();
    (nearest(keys_at).or_else(|| nearest(handles_at))).unwrap_or(Grabbed::Background)
}

/// A key or a handle dragged where the pointer is, one undo entry per drag; the background
/// dragged pans the view.
fn drag(
    ui: &Ui,
    response: &Response,
    mapping: &PlotMapping,
    keys: &[Key],
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    if response.drag_started()
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
    {
        memory.drag = Some(Drag {
            grabbed: grabbed_at(mapping, keys, origin),
            values: mapping.view.values,
        });
    }
    if let Some(drag) = memory.drag
        && response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let at = mapping.to_data(pointer);
        match drag.grabbed {
            Grabbed::Key(id) => {
                if let Some(key) = key_of(keys, id) {
                    commands.push(edits.set_position(key, at.x)?);
                    commands.push(edits.set_value(key, &Value::Number(NumberValue(at.y)))?);
                }
            }
            Grabbed::LeftHandle(id) | Grabbed::RightHandle(id) => {
                if let Some(key) = key_of(keys, id) {
                    let member = match drag.grabbed {
                        Grabbed::LeftHandle(_) => KeyframeTable::LEFT_HANDLE,
                        _ => KeyframeTable::RIGHT_HANDLE,
                    };
                    commands.push(edits.set_handle(key, member, at - key.point())?);
                }
            }
            Grabbed::Background => {
                let shift = f64::from(response.drag_delta().x) * mapping.arguments_per_point();
                memory.arguments = Some(mapping.view.arguments - DVec2::splat(shift));
            }
        }
    }
    if response.drag_stopped()
        && let Some(drag) = memory.drag.take()
    {
        let released = match drag.grabbed {
            Grabbed::Key(id) | Grabbed::LeftHandle(id) | Grabbed::RightHandle(id) => {
                key_of(keys, id)
            }
            Grabbed::Background => None,
        };
        if let Some(key) = released {
            commands.push(edits.end_entry(key));
        }
    }
    Ok(())
}

/// A double click on the background adds a key where it is, its segment as the one it falls in.
fn add_on_double_click(
    response: &Response,
    mapping: &PlotMapping,
    keys: &[Key],
    edits: &KeyEdits,
    commands: &mut CommandQueue,
) -> Result<()> {
    if response.double_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && grabbed_at(mapping, keys, pointer) == Grabbed::Background
    {
        // Where it is clicked, never sampled from the curve: a key is what the user puts there.
        let at = mapping.to_data(pointer);
        let interpolation = (keys.iter().rev())
            .find(|key| key.position <= at.x)
            .map_or(Interpolation::Linear, |before| before.interpolation);
        let value = Value::Number(NumberValue(at.y));
        commands.push(edits.add(at.x, &value, interpolation)?);
    }
    Ok(())
}

/// Ctrl + scroll zooms the positions shown around the pointer.
fn zoom(ui: &Ui, response: &Response, mapping: &PlotMapping, memory: &mut Memory) {
    if !response.hovered() {
        return;
    }
    let zoom = ui.input(|input| input.zoom_delta());
    if zoom != 1.0
        && let Some(pointer) = response.hover_pos()
    {
        let around = mapping.to_data(pointer).x;
        let arguments = mapping.view.arguments;
        let scale = 1.0 / f64::from(zoom);
        memory.arguments = Some(DVec2::new(
            around + (arguments.x - around) * scale,
            around + (arguments.y - around) * scale,
        ));
    }
}

/// The menu of the key right-clicked: delete it, set how its segment goes to the next key, or
/// shape that segment as a preset Bezier curve.
fn menu(
    response: &Response,
    mapping: &PlotMapping,
    keys: &[Key],
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        memory.menu_on = match grabbed_at(mapping, keys, pointer) {
            Grabbed::Key(id) => Some(id),
            Grabbed::LeftHandle(_) | Grabbed::RightHandle(_) | Grabbed::Background => None,
        };
    }
    let Some(id) = memory.menu_on else {
        return Ok(());
    };
    let Some(index) = keys.iter().position(|key| key.id == id) else {
        memory.menu_on = None;
        return Ok(());
    };
    let (Some(key), next) = (keys.get(index), keys.get(index + 1)) else {
        return Ok(());
    };
    let mut outcome = Ok(());
    response.context_menu(|ui| {
        outcome = key_menu(ui, key, next, edits, commands);
    });
    outcome
}

fn key_menu(
    ui: &mut Ui,
    key: &Key,
    next: Option<&Key>,
    edits: &KeyEdits,
    commands: &mut CommandQueue,
) -> Result<()> {
    if ui.button("Delete the key").clicked() {
        commands.push(edits.remove(key));
        ui.close();
    }
    ui.separator();
    interpolation_menu(ui, key, edits, commands)?;
    let Some(next) = next else {
        return Ok(());
    };
    ui.separator();
    // The handles of CSS's ease curves, along the segment.
    let span = next.position - key.position;
    for (label, out_along, in_along) in [
        ("Ease in", 0.42, 0.0),
        ("Ease out", 0.0, 0.42),
        ("Ease in-out", 0.42, 0.42),
    ] {
        if ui.button(label).clicked() {
            commands.push(KeyEdits::batch(
                label,
                vec![
                    edits.set_interpolation(key, Interpolation::Bezier)?,
                    edits.set_handle(
                        key,
                        KeyframeTable::RIGHT_HANDLE,
                        DVec2::new(out_along * span, 0.0),
                    )?,
                    edits.set_handle(
                        next,
                        KeyframeTable::LEFT_HANDLE,
                        DVec2::new(-in_along * span, 0.0),
                    )?,
                ],
            ));
            ui.close();
        }
    }
    Ok(())
}
