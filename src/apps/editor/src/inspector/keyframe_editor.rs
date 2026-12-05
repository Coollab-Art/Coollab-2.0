//! The keyframe editor of a `KeyframeTable` of a number: its keys and their Bezier handles drawn
//! over the plot of the function they shape, rendered by the UiNode's widget render
//! (`editor_state::widget_renders`). Keys and handles are dragged freely, a double click adds a key
//! where it is, and a right click on a key opens its menu. Dragging the background pans the view
//! along the positions, Ctrl + scroll zooms it; the view's values span the keys and their handles.

use super::keys::{Key, KeyEdits, read_keys};
use crate::command::CommandQueue;
use crate::document::TableAt;
use crate::editor_state::{WidgetImage, WidgetRenders, WidgetRequest};
use egui::{Color32, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use runtime::PlotView;
use slots::prelude::glam::DVec2;
use slots::{Interpolation, KeyframeTable};
use table::{AuthoredTable, RowId};
use utils::{ImageSize, Result};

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
    let edits = KeyEdits { at };
    let id = egui::Id::new(("keyframe_editor", at));
    let mut memory: Memory = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click_and_drag());
    let view = PlotView {
        arguments: memory.arguments.unwrap_or_else(|| arguments_of(&keys)),
        values: (memory.drag.map(|drag| drag.values)).unwrap_or_else(|| values_of(&keys)),
    };
    let frame = Frame { rect, view };

    let pixels_per_point = ui.ctx().pixels_per_point();
    let request = WidgetRequest {
        size: ImageSize::new_clamped(
            (rect.width() * pixels_per_point).round() as u32,
            (rect.height() * pixels_per_point).round() as u32,
        ),
        view,
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    let failure = match widget_renders.show(at, request) {
        WidgetImage::Shown(texture) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(texture, rect, uv, Color32::WHITE);
            None
        }
        WidgetImage::Waiting => None,
        WidgetImage::Failed(error) => Some(error.to_string()),
    };
    draw_keys(ui, &frame, &keys, memory.drag.map(|drag| drag.grabbed));

    interact(ui, &response, &frame, &keys, &edits, &mut memory, commands)?;
    menu(&response, &frame, &keys, &edits, &mut memory, commands)?;
    ui.data_mut(|data| data.insert_temp(id, memory));
    if let Some(failure) = failure {
        ui.colored_label(ui.visuals().warn_fg_color, failure);
    }
    Ok(())
}

/// Where a plot's data lands on the screen.
struct Frame {
    rect: Rect,
    view: PlotView,
}

impl Frame {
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
fn arguments_of(keys: &[Key]) -> DVec2 {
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
    for (index, key) in keys.iter().enumerate() {
        let point = key.point();
        if key.interpolation == Interpolation::Bezier && index + 1 < keys.len() {
            handles.push((
                Grabbed::RightHandle(key.id),
                point,
                point + key.right_handle,
            ));
        }
        if index > 0 && keys[index - 1].interpolation == Interpolation::Bezier {
            handles.push((Grabbed::LeftHandle(key.id), point, point + key.left_handle));
        }
    }
    handles
}

fn draw_keys(ui: &Ui, frame: &Frame, keys: &[Key], grabbed: Option<Grabbed>) {
    let painter = ui.painter_at(frame.rect);
    let visuals = ui.visuals();
    let handle_color = visuals.weak_text_color();
    for (_, point, end) in shown_handles(keys) {
        let (from, to) = (frame.to_screen(point), frame.to_screen(end));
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
        let center = frame.to_screen(key.point());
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
fn grabbed_at(frame: &Frame, keys: &[Key], pos: Pos2) -> Grabbed {
    let nearest = |candidates: Vec<(Grabbed, DVec2)>| {
        (candidates.into_iter())
            .map(|(grabbed, point)| (grabbed, frame.to_screen(point).distance(pos)))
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

fn key_of(keys: &[Key], id: RowId) -> Option<&Key> {
    keys.iter().find(|key| key.id == id)
}

/// Drags, the double click adding a key, and the zoom.
fn interact(
    ui: &Ui,
    response: &Response,
    frame: &Frame,
    keys: &[Key],
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    if response.drag_started()
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
    {
        memory.drag = Some(Drag {
            grabbed: grabbed_at(frame, keys, origin),
            values: frame.view.values,
        });
    }
    if let Some(drag) = memory.drag
        && response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let at = frame.to_data(pointer);
        match drag.grabbed {
            Grabbed::Key(id) => {
                if let Some(key) = key_of(keys, id) {
                    commands.push(edits.set_position(key, at.x)?);
                    commands.push(edits.set_value(key, &[at.y])?);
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
                let shift = f64::from(response.drag_delta().x) * frame.arguments_per_point();
                memory.arguments = Some(frame.view.arguments - DVec2::splat(shift));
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
    if response.double_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && grabbed_at(frame, keys, pointer) == Grabbed::Background
    {
        // Where it is clicked, never sampled from the curve: a key is what the user puts there.
        let at = frame.to_data(pointer);
        let interpolation = (keys.iter().rev())
            .find(|key| key.position <= at.x)
            .map_or(Interpolation::Linear, |before| before.interpolation);
        commands.push(edits.add(keys, at.x, &[at.y], interpolation)?);
    }
    if response.hovered() {
        let zoom = ui.input(|input| input.zoom_delta());
        if zoom != 1.0
            && let Some(pointer) = response.hover_pos()
        {
            let around = frame.to_data(pointer).x;
            let arguments = frame.view.arguments;
            let scale = 1.0 / f64::from(zoom);
            memory.arguments = Some(DVec2::new(
                around + (arguments.x - around) * scale,
                around + (arguments.y - around) * scale,
            ));
        }
    }
    Ok(())
}

/// The menu of the key right-clicked: delete it, set how its segment goes to the next key, or
/// shape that segment as a preset Bezier curve.
fn menu(
    response: &Response,
    frame: &Frame,
    keys: &[Key],
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        memory.menu_on = match grabbed_at(frame, keys, pointer) {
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
    let key = &keys[index];
    let next = keys.get(index + 1);
    let mut failed = Ok(());
    response.context_menu(|ui| {
        failed = key_menu(ui, key, next, edits, commands);
    });
    failed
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
    ui.label("To the next key:");
    for (interpolation, label) in [
        (Interpolation::Constant, "Constant"),
        (Interpolation::Linear, "Linear"),
        (Interpolation::Bezier, "Bezier"),
    ] {
        if ui
            .selectable_label(key.interpolation == interpolation, label)
            .clicked()
        {
            commands.push(edits.set_interpolation(key, interpolation)?);
            ui.close();
        }
    }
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
