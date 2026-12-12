//! The colour ramp of a `KeyframeTable` of colours: the ramp of the function its keys shape,
//! rendered by the UiNode's widget render (`editor_state::widget_renders`) in its own space -
//! mixed in Oklab, premultiplied - over the transparency checkerboard, a mark under it per key.
//! A click on the ramp adds a key there, selected, and a press dragged moves it; a mark is
//! dragged along, between 0 and 1, or well below the widget to delete its key as it is released,
//! selected to edit its colour with the Inspector's colour widget, and right-clicked for its menu.
//! Under it, "+" adds a key in the widest gap and "-" deletes the selected one. A key is always
//! selected while there is one: the one nearest the last selected, once that one is gone.

use super::keys::{
    AxisMapping, Key, KeyEdits, cached_keys, interpolation_before, key_menu_head, key_of, menu_key,
    nearest_within, on_pixels, span_of, widget_size,
};
use super::value_widgets::color_picker;
use egui::emath::GuiRounding;
use crate::command::CommandQueue;
use crate::command::commands::table::new_row_id;
use crate::document::TableAt;
use crate::editor_state::{PlotView, WidgetImage, WidgetRenders, WidgetRequest};
use crate::errors::show_error_body;
use crate::number_widget::{NumberWidget, gesture_ended};
use crate::preview::paint_checkerboard;
use crate::random::random_u64;
use crate::widgets::{Enabled, add_enabled};
use coollab_formats::DrawnBy;
use egui::{Color32, Pos2, Rect, Response, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use egui_phosphor::regular;
use slots::prelude::glam::DVec2;
use slots::prelude::{ColorValue, Value};
use slots::{Domain, DragSpeed};
use table::{AuthoredTable, RowId};
use utils::{Clamped, Error, Result};

const BAR_HEIGHT: f32 = 24.0;
/// A mark's body, under the ramp.
const MARK_BODY_HEIGHT: f32 = 13.0;
/// Half a mark's width, which the ramp is inset by on either side.
pub(crate) const MARK_HALF_WIDTH: f32 = 5.0;
/// A mark's roof, the triangle pointing at its position, over the ramp's bottom.
const MARK_ROOF_HEIGHT: f32 = 6.0;
/// The edge of a mark around its colour.
const MARK_MARGIN: f32 = 2.0;
/// What a screen reader, or a test, calls the ramp and its marks.
pub(crate) const RAMP_LABEL: &str = "Colour ramp";
/// How far below the widget, in widget heights, a mark dragged is deleted as it is released: far
/// enough that a mark dragged along the ramp, a little off it, never is.
const DELETE_DISTANCE_IN_HEIGHTS: f32 = 1.5;
/// How far from a mark a press still grabs it.
const GRAB_RADIUS: f32 = 9.0;

/// What the ramp keeps between frames: the marks selected, dragged, and whose menu is open.
#[derive(Clone, Default)]
struct Memory {
    selected: Option<RowId>,
    dragged: Option<RowId>,
    menu_on: Option<RowId>,
    /// The key added by the last press, until its row is read: selected, dragged and edited
    /// before then, so the widgets editing it do not vanish for the frame between.
    added: Option<Key>,
    /// The mark dragged is past the delete limit: hidden, its key deleted if released there.
    deleting: bool,
    /// Where the key selected last was, whose nearest key is selected once it is gone.
    selected_position: f64,
}

pub(super) fn color_ramp(
    ui: &mut Ui,
    at: &TableAt,
    table: &AuthoredTable,
    revision: u64,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) -> Result<()> {
    let keys = cached_keys(ui, at, revision, table)?;
    let edits = KeyEdits { at, table };
    let id = egui::Id::unique(("color_ramp", at));
    let mut memory: Memory = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    if (memory.added.as_ref()).is_some_and(|added| key_of(&keys, added.id).is_some()) {
        memory.added = None;
    }
    keep_a_key_selected(&keys, &mut memory);
    let span = ramp_span(&keys);

    // One response for the ramp and the marks under it, so a press on either is one gesture.
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), BAR_HEIGHT + MARK_BODY_HEIGHT),
        Sense::click_and_drag(),
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Unknown, ui.is_enabled(), RAMP_LABEL));
    // Half a mark in from either side, so the marks of keys at 0 and 1 show whole.
    let (bar, strip) =
        (rect.shrink2(vec2(MARK_HALF_WIDTH, 0.0))).split_top_bottom_at_y(rect.top() + BAR_HEIGHT);
    let bar = on_pixels(ui, bar);
    let request = WidgetRequest {
        size: widget_size(ui, bar, Some(1)),
        view: PlotView {
            arguments: span,
            ..PlotView::default()
        },
        drawn_by: DrawnBy::ColorPlot,
    };
    let failure = draw_bar(ui, bar, widget_renders.show(at, request));
    let along = AxisMapping {
        screen: bar.x_range(),
        span,
    };

    let hidden = memory.dragged.filter(|_| memory.deleting);
    draw_marks(ui, strip, &keys, &along, memory.selected, hidden);
    press(
        ui,
        &response,
        bar,
        &keys,
        &along,
        &edits,
        &mut memory,
        commands,
    )?;
    drag(
        &response,
        rect.bottom() + DELETE_DISTANCE_IN_HEIGHTS * rect.height(),
        &keys,
        &along,
        &edits,
        &mut memory,
        commands,
    )?;
    menu(
        &response,
        strip,
        &keys,
        &along,
        &edits,
        &mut memory,
        commands,
    )?;
    if let Some(failure) = failure {
        ui.vertical(|ui| show_error_body(ui, &failure));
    }
    let selected = selected_key(&keys, &memory).cloned();
    // Half a mark under the marks, the buttons, then the selected key's widgets, on one line.
    ui.add_space((MARK_ROOF_HEIGHT + MARK_BODY_HEIGHT) / 2.0);
    ui.horizontal(|ui| -> Result<()> {
        add_and_delete_buttons(ui, &keys, selected.as_ref(), &edits, &mut memory, commands)?;
        if let Some(selected) = &selected {
            edit_selected_key(ui, selected, &edits, commands)?;
        }
        Ok(())
    })
    .inner?;
    match selected {
        Some(selected) => memory.selected_position = selected.position,
        None => (memory.selected, memory.added) = (None, None),
    }
    ui.data_mut(|data| data.insert_temp(id, memory));
    Ok(())
}

/// The key selected: in `keys`, or the one just added, before its row is read.
fn selected_key<'k>(keys: &'k [Key], memory: &'k Memory) -> Option<&'k Key> {
    let selected = memory.selected?;
    let added = (memory.added.as_ref()).filter(|added| added.id == selected);
    key_of(keys, selected).or(added)
}

/// Selects the key nearest the last selected when no key is - it was deleted, or none was yet -
/// the leftmost of two as near.
fn keep_a_key_selected(keys: &[Key], memory: &mut Memory) {
    if selected_key(keys, memory).is_some() {
        return;
    }
    let distance = |key: &Key| (key.position - memory.selected_position).abs();
    memory.selected = (keys.iter())
        .min_by(|a, b| {
            (distance(a).total_cmp(&distance(b))).then(a.position.total_cmp(&b.position))
        })
        .map(|key| key.id);
}

/// "-" deletes the key selected, "+" adds one in the middle of the widest gap between the marks
/// and the ends of the ramp.
fn add_and_delete_buttons(
    ui: &mut Ui,
    keys: &[Key],
    selected: Option<&Key>,
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    let can_delete = Enabled::when(
        selected.is_some(),
        "There is no key to delete: add one with \"+\" or a click on the ramp",
    );
    let delete = icon_button(ui, can_delete, regular::MINUS, DELETE_LABEL);
    if delete.clicked()
        && let Some(selected) = selected
    {
        commands.push(edits.remove(selected));
    }
    let add = icon_button(ui, Enabled::Yes, regular::PLUS, ADD_LABEL);
    if add.clicked() {
        add_key(keys, widest_gap_middle(keys), edits, memory, commands)?;
    }
    // Apart from the selected key's widgets after them.
    ui.add_space(add.rect.width() / 2.0);
    Ok(())
}

/// What a screen reader, a test or a tooltip calls the button deleting the key selected.
pub(crate) const DELETE_LABEL: &str = "Delete the selected key";
/// What a screen reader, a test or a tooltip calls the button adding a key.
pub(crate) const ADD_LABEL: &str = "Add a key in the widest gap";

/// A framed button showing `icon`, named `label` and telling it on hover.
fn icon_button(ui: &mut Ui, enabled: Enabled, icon: &str, label: &'static str) -> Response {
    let is_enabled = matches!(enabled, Enabled::Yes);
    let response = add_enabled(ui, enabled, egui::Button::new(icon));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, is_enabled, label));
    response.on_hover_text(label)
}

/// The middle of the widest gap between the keys and the ends of the ramp, 0 and 1: the leftmost
/// of gaps as wide.
fn widest_gap_middle(keys: &[Key]) -> f64 {
    let mut bounds: Vec<f64> = (keys.iter().map(|key| on_ramp(key.position)))
        .chain([0.0, 1.0])
        .collect();
    bounds.sort_by(f64::total_cmp);
    // Gaps as wide but for the rounding of their positions count as as wide.
    const SAME_WIDTH: f64 = 1e-9;
    let mut widest = (0.0, f64::NEG_INFINITY);
    for pair in bounds.windows(2) {
        let (start, width) = (pair[0], pair[1] - pair[0]);
        if width > widest.1 + SAME_WIDTH {
            widest = (start, width);
        }
    }
    widest.0 + widest.1 / 2.0
}

/// The positions the ramp spans: 0 to 1, and any key beyond.
fn ramp_span(keys: &[Key]) -> DVec2 {
    let positions = (keys.iter().map(|key| key.position)).chain([0.0, 1.0]);
    span_of(positions).unwrap_or(DVec2::new(0.0, 1.0))
}

/// The key whose mark along the bar is nearest `pos`, within reach.
fn mark_at(along: &AxisMapping, keys: &[Key], pos: Pos2) -> Option<RowId> {
    let distances =
        (keys.iter()).map(|key| (key.id, (along.to_screen(key.position) - pos.x).abs()));
    nearest_within(distances, GRAB_RADIUS)
}

/// The checkerboard, the ramp over it, and an outline; why there is no ramp, if there is none.
fn draw_bar(ui: &Ui, bar: Rect, image: WidgetImage) -> Option<Error> {
    paint_checkerboard(ui, bar);
    // Unclipped: the outline is outside the bar.
    let painter = ui.painter();
    let failure = image.paint(painter, bar);
    painter.rect_stroke(
        bar,
        0.0,
        Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
        egui::StrokeKind::Outside,
    );
    failure
}

/// A mark per key but the `hidden` one, as V1's gradient drew them: a roof over the ramp's bottom
/// pointing at its position, over a body under the ramp, filled with its colour but for a lighter
/// edge, the selected one outlined. On whole pixels, so the colour sits in the middle of its mark.
fn draw_marks(
    ui: &Ui,
    strip: Rect,
    keys: &[Key],
    along: &AxisMapping,
    selected: Option<RowId>,
    hidden: Option<RowId>,
) {
    let painter =
        ui.painter_at(strip.expand2(vec2(MARK_HALF_WIDTH, MARK_ROOF_HEIGHT) + vec2(2.0, 2.0)));
    let visuals = ui.visuals();
    // Lighter than the panel, so the marks stand out of it; the selected one's as strong as text.
    let edge = (visuals.widgets.inactive.bg_fill).lerp_to_gamma(visuals.text_color(), 0.45);
    let pixels_per_point = ui.pixels_per_point();
    // On whole pixels, so no edge is blended into the panel half a pixel off: a selected mark's
    // bottom row, half white, would look grey.
    let on_pixel = |coordinate: f32| coordinate.round_to_pixels(pixels_per_point);
    let (eaves, bottom) = (on_pixel(strip.top()), on_pixel(strip.bottom()));
    // Lengths on whole pixels too, so each side lands on one from a mark's x.
    let (mark_half_width, swatch_half_width) = (
        on_pixel(MARK_HALF_WIDTH),
        on_pixel(MARK_HALF_WIDTH - MARK_MARGIN),
    );
    let swatch_bottom = bottom - on_pixel(MARK_MARGIN);
    for key in keys.iter().filter(|key| Some(key.id) != hidden) {
        let x = on_pixel(along.to_screen(key.position));
        let top = eaves - MARK_ROOF_HEIGHT;
        let body = if selected == Some(key.id) {
            visuals.strong_text_color()
        } else {
            edge
        };
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(x, top),
                pos2(x + mark_half_width, eaves),
                pos2(x + mark_half_width, bottom),
                pos2(x - mark_half_width, bottom),
                pos2(x - mark_half_width, eaves),
            ],
            body,
            Stroke::NONE,
        ));
        // The mark's shape, MARK_MARGIN in from its sides: its roof's too.
        let peak = top + MARK_MARGIN * MARK_HALF_WIDTH.hypot(MARK_ROOF_HEIGHT) / MARK_HALF_WIDTH;
        let swatch_eaves = peak + MARK_ROOF_HEIGHT * swatch_half_width / mark_half_width;
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(x, peak),
                pos2(x + swatch_half_width, swatch_eaves),
                pos2(x + swatch_half_width, swatch_bottom),
                pos2(x - swatch_half_width, swatch_bottom),
                pos2(x - swatch_half_width, swatch_eaves),
            ],
            color32_of(&key.value),
            Stroke::NONE,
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
        (color.channels()).map(|channel| (channel.clamped(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgba_unmultiplied(red, green, blue, alpha)
}

/// A press on the ramp adds a key there, a press on the marks picks the one it is on: either
/// selected, and dragged if the press is.
#[expect(
    clippy::too_many_arguments,
    reason = "the widget's state, each part apart"
)]
fn press(
    ui: &Ui,
    response: &Response,
    bar: Rect,
    keys: &[Key],
    along: &AxisMapping,
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    // A drag from where it was pressed; a click where it was released, egui forgetting the press
    // then - it moved too little to tell.
    let origin = if response.drag_started() {
        ui.input(|input| input.pointer.press_origin())
    } else if response.clicked() {
        response.interact_pointer_pos()
    } else {
        return Ok(());
    };
    let Some(origin) = origin else {
        return Ok(());
    };
    // A press on a mark, its roof over the ramp included, picks it; elsewhere on the ramp adds a
    // key; beside the marks keeps the selection.
    let on_mark = (origin.y >= bar.bottom() - MARK_ROOF_HEIGHT)
        .then(|| mark_at(along, keys, origin))
        .flatten();
    let pressed = match on_mark {
        Some(mark) => Some(mark),
        None if bar.contains(origin) => Some(add_key(
            keys,
            along.to_data(origin.x),
            edits,
            memory,
            commands,
        )?),
        None => None,
    };
    if pressed.is_some() {
        memory.selected = pressed;
    }
    if response.drag_started() {
        memory.dragged = pressed;
    }
    Ok(())
}

/// Adds a key at `position` and selects it, holding it until its row is read.
fn add_key(
    keys: &[Key],
    position: f64,
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<RowId> {
    let key = new_key(keys, position)?;
    commands.push(edits.add(Some(key.id), key.position, &key.value, key.interpolation)?);
    let id = key.id;
    (memory.selected, memory.added) = (Some(id), Some(key));
    Ok(id)
}

/// A key at `position`, held between 0 and 1, of a random opaque colour, its segment as the one
/// it falls in: the user picks its colour next, as V1's gradient had it.
fn new_key(keys: &[Key], position: f64) -> Result<Key> {
    let position = on_ramp(position);
    let bits = random_u64()?;
    let channel = |shift: u32| f32::from((bits >> shift) as u16) / f32::from(u16::MAX);
    Ok(Key {
        id: new_row_id()?,
        position,
        value: Value::Color(ColorValue::new(channel(0), channel(16), channel(32), 1.0)),
        interpolation: interpolation_before(keys, position),
        left_handle: DVec2::ZERO,
        right_handle: DVec2::ZERO,
    })
}

/// `position` held where a key is put with the mouse: between 0 and 1, the ramp's own positions,
/// as the position widget holds it (`Domain::UNIT`).
fn on_ramp(position: f64) -> f64 {
    position.clamped(0.0, 1.0)
}

/// The key dragged follows the pointer along, held between 0 and 1, one undo entry per drag;
/// released below `delete_limit`, it is deleted, and hidden while there, so dragging it back up
/// keeps it.
fn drag(
    response: &Response,
    delete_limit: f32,
    keys: &[Key],
    along: &AxisMapping,
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    let Some(dragged) = memory.dragged else {
        return Ok(());
    };
    // The key just added is dragged before its row is read.
    let added = (memory.added.as_ref()).filter(|added| added.id == dragged);
    let key = key_of(keys, dragged).or(added).cloned();
    if let Some(key) = &key
        && response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        memory.deleting = pointer.y > delete_limit;
        if !memory.deleting {
            let position = on_ramp(along.to_data(pointer.x));
            commands.push(edits.set_position(key, position)?);
        }
    }
    if response.drag_stopped() {
        if let Some(key) = &key {
            commands.push(edits.end_entry(key));
            if memory.deleting {
                commands.push(edits.remove(key));
            }
        }
        (memory.dragged, memory.deleting) = (None, false);
    }
    Ok(())
}

/// The menu of the mark right-clicked: delete its key, or set how its segment goes to the next.
fn menu(
    response: &Response,
    strip: Rect,
    keys: &[Key],
    along: &AxisMapping,
    edits: &KeyEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) -> Result<()> {
    // Only a mark has a menu, its roof over the ramp included: a right click on the ramp opens none.
    let key_at = |pointer: Pos2| {
        if pointer.y < strip.top() - MARK_ROOF_HEIGHT {
            return None;
        }
        mark_at(along, keys, pointer)
    };
    let Some((key, _)) = menu_key(response, keys, &mut memory.menu_on, key_at) else {
        return Ok(());
    };
    let mut outcome = Ok(());
    response.context_menu(|ui| {
        outcome = key_menu_head(ui, key, edits, commands);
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
    ui.label("Position");
    ui.add_space(2.5);
    let mut position = key.position;
    let dragged = ui.add(
        NumberWidget::new(&mut position)
            .speed(DragSpeed::Linear { per_cm: 0.1 })
            .domain(Some(Domain::UNIT)),
    );
    if dragged.changed() {
        commands.push(edits.set_position(key, position)?);
    }
    let mut color = match key.value {
        Value::Color(color) => color,
        _ => ColorValue::WHITE,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys_at(positions: &[f64]) -> Vec<Key> {
        (positions.iter().enumerate())
            .map(|(index, &position)| Key {
                id: RowId::from_raw(index as u64),
                position,
                value: Value::Color(ColorValue::WHITE),
                interpolation: slots::Interpolation::Linear,
                left_handle: DVec2::ZERO,
                right_handle: DVec2::ZERO,
            })
            .collect()
    }

    #[test]
    fn a_key_is_added_in_the_widest_gap_the_leftmost_of_gaps_as_wide() {
        assert_eq!(widest_gap_middle(&[]), 0.5);
        assert_eq!(widest_gap_middle(&keys_at(&[0.0, 1.0])), 0.5);
        assert_eq!(widest_gap_middle(&keys_at(&[1.0, 0.7, 0.0])), 0.35);
        // The gap before the first key and after the last count, and of 3 as wide, the leftmost.
        assert_eq!(widest_gap_middle(&keys_at(&[0.25, 0.5, 0.75])), 0.125);
        assert!(
            (widest_gap_middle(&keys_at(&[0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0])) - 1.0 / 6.0).abs()
                < 1e-12
        );
    }
}
