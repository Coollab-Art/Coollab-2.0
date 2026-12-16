//! The band editor of an Audio Levels UiNode: the spectrum it hears, rendered by its widget render
//! (`editor_state::widget_renders`, `WidgetSubject::Spectrum`) on Spectrum's logarithmic axis, each
//! band drawn over it as the range of frequencies it reads, through the mapping Spectrum's code
//! reads its argument by (`coollab_formats::spectrum_position`), so a band sits over the curve it
//! reads. Each band has a lane of its own, in their order, so a band covering the others (Volume)
//! is grabbed as easily as they are.

use super::keys::{AxisMapping, on_pixels, widget_size};
use crate::command::CommandQueue;
use crate::command::commands::audio_levels::{
    AddBand, RemoveBand, RenameBand, SetBandSpan, new_band_id,
};
use crate::command::commands::{graph, history};
use crate::document::{NodeId, ProjectedNode, ValueAddress, input_id};
use crate::editor_state::{PlotView, WidgetRenders, WidgetRequest, WidgetSubject};
use crate::errors::{Errors, Location, show_error_body};
use crate::widgets::{self, Enabled, context_menu, icon_button};
use coollab_formats::{
    AudioBands, BandId, DrawnBy, spectrum_frequency_in_hertz, spectrum_position,
};
use egui::{
    Align2, Color32, FontId, Pos2, Rect, Response, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use egui_noodle::InputId;
use egui_phosphor::regular;
use slots::SlotId;
use slots::prelude::glam::DVec2;
use slots::prelude::{FrequencyValue, NumberValue, Value, band_span_in_hertz};
use std::collections::BTreeSet;
use utils::{Clamped, Result};

/// The widget's height while its lanes fit in it.
const MIN_HEIGHT: f32 = 120.0;
/// The least height of a band's lane: more bands grow the widget.
const MIN_LANE_HEIGHT: f32 = 18.0;
/// How far from a band's edge a press still grabs that edge.
const GRAB_RADIUS: f32 = 5.0;
/// The narrowest a band is dragged to, in octaves: still wide enough to grab.
const MIN_WIDTH_IN_OCTAVES: f64 = 0.05;
/// The frequencies marked along the axis, and their labels.
const MARKED_FREQUENCIES: [(f64, &str); 3] =
    [(100.0, "100 Hz"), (1000.0, "1 kHz"), (10_000.0, "10 kHz")];
/// What a screen reader, or a test, calls the widget and its buttons.
pub(crate) const SPECTRUM_LABEL: &str = "Spectrum and bands";
pub(crate) const ADD_BAND_LABEL: &str = "Add a band";
pub(crate) const REMOVE_BAND_LABEL: &str = "Remove the band";
/// The plot's view: Spectrum's whole axis, its levels from 0 to 1 with a margin.
const VIEW: PlotView = PlotView {
    arguments: DVec2::new(0.0, 1.0),
    values: DVec2::new(-0.05, 1.05),
};

/// What the editor keeps between frames.
#[derive(Clone, Default)]
struct Memory {
    /// The band whose center and width the Inspector shows.
    selected: Option<BandId>,
    /// The index of the selected band among the bands, as of the last frame it was there: once it
    /// is gone, the band now at that index is selected, or the last one.
    selected_index: usize,
    /// The band added by the last double click or "+", until the document holds it: selected
    /// before then, so the selection does not jump away for the frame between.
    added: Option<BandId>,
    /// The drag under way, from the press to the release.
    drag: Option<Drag>,
    /// The band whose menu is open.
    menu_on: Option<BandId>,
}

#[derive(Clone, Copy)]
struct Drag {
    band: BandId,
    /// What the drag sets, decided at the press.
    target: DragTarget,
    /// Where the press was.
    press_x: f32,
}

/// What a drag of a band sets.
#[derive(Clone, Copy)]
enum DragTarget {
    /// Its center, shifted by as much as the pointer since the press, from where it was then.
    Center { at_press_in_hertz: f64 },
    /// Its width, an edge dragged about its center a wire feeds.
    Width,
    /// Its span, the edge `end` dragged, the other staying at `kept_in_hertz`, where it was at
    /// the press.
    Span { end: End, kept_in_hertz: f64 },
}

/// What of a band the pointer is on.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Body,
    Edge(End),
}

/// One end of a band.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Low,
    High,
}

/// A band as it is shown: its center and width as its inputs take them.
struct ShownBand {
    id: BandId,
    name: String,
    center_in_hertz: f64,
    width_in_octaves: f64,
    center_slot: SlotId,
    width_slot: SlotId,
}

impl ShownBand {
    /// The lowest and the highest frequency it reads.
    fn span_in_hertz(&self) -> (f64, f64) {
        band_span_in_hertz(self.center_in_hertz, self.width_in_octaves)
    }

    /// [`Self::span_in_hertz`] as positions on Spectrum's axis.
    fn span_on_axis(&self) -> (f64, f64) {
        let (low, high) = self.span_in_hertz();
        (spectrum_position(low), spectrum_position(high))
    }
}

/// The spectrum `node`, the Audio Levels UiNode `id`, hears, its `bands` over it, then
/// [`band_toolbar`]. Returns the band selected, whose center and width the Inspector shows under
/// it, before the shared floor, attack and release.
pub(super) fn band_editor(
    ui: &mut Ui,
    (id, node): (NodeId, &ProjectedNode),
    bands: &AudioBands,
    wired: &BTreeSet<InputId>,
    widget_renders: &mut WidgetRenders,
    errors: &mut Errors,
    commands: &mut CommandQueue,
) -> Result<Option<BandId>> {
    let shown = shown_bands(node, bands)?;
    let memory_id = egui::Id::unique(("band_editor", id));
    let mut memory: Memory = ui.data(|data| data.get_temp(memory_id)).unwrap_or_default();
    if (memory.added).is_some_and(|added| shown.iter().any(|band| band.id == added)) {
        memory.added = None;
    }
    keep_a_band_selected(&shown, &mut memory);

    let height = MIN_HEIGHT.max(MIN_LANE_HEIGHT * shown.len() as f32);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(Role::Unknown, ui.is_enabled(), SPECTRUM_LABEL));
    let rect = on_pixels(ui, rect);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    let request = WidgetRequest {
        size: widget_size(ui, rect, None),
        view: VIEW,
        drawn_by: DrawnBy::Plot,
    };
    let failure = (widget_renders.show(WidgetSubject::Spectrum(id), request)).paint(&painter, rect);
    let lanes = Lanes {
        rect,
        count: shown.len(),
        axis: AxisMapping {
            screen: rect.x_range(),
            span: VIEW.arguments,
        },
    };
    draw_marked_frequencies(ui, &lanes);
    draw_bands(ui, &lanes, &shown, memory.selected);

    let edits = BandEdits { node: id, wired };
    select_and_add(&response, &lanes, &shown, id, &mut memory, errors, commands);
    drag_band(ui, &response, &lanes, &shown, &edits, &mut memory, commands);
    band_menu(&response, &lanes, &shown, id, &mut memory, commands);
    if let Some(failure) = failure {
        ui.vertical(|ui| show_error_body(ui, &failure));
    }
    band_toolbar(ui, id, &shown, &mut memory, errors, commands);
    if let Some(index) =
        (memory.selected).and_then(|selected| shown.iter().position(|band| band.id == selected))
    {
        memory.selected_index = index;
    }
    let selected = memory.selected;
    ui.data_mut(|data| data.insert_temp(memory_id, memory));
    Ok(selected)
}

/// "+" adds a band at 1 kHz, "-" removes the selected band, then the selected band's name.
fn band_toolbar(
    ui: &mut Ui,
    node: NodeId,
    shown: &[ShownBand],
    memory: &mut Memory,
    errors: &mut Errors,
    commands: &mut CommandQueue,
) {
    let selected =
        (memory.selected).and_then(|selected| shown.iter().find(|band| band.id == selected));
    ui.horizontal(|ui| {
        if icon_button(ui, Enabled::Yes, regular::PLUS, ADD_BAND_LABEL)
            .on_hover_text(ADD_BAND_LABEL)
            .clicked()
        {
            add_band(node, None, memory, errors, commands);
        }
        let Some(selected) = selected else {
            return;
        };
        if icon_button(ui, may_remove(shown), regular::MINUS, REMOVE_BAND_LABEL)
            .on_hover_text(REMOVE_BAND_LABEL)
            .clicked()
        {
            commands.push(RemoveBand {
                node,
                band: selected.id,
            });
        }
        let draft_id = egui::Id::unique(("band_name", node, selected.id));
        let (_, committed) = widgets::text_field_committed_on_blur(
            ui,
            draft_id,
            &selected.name,
            widgets::Lines::One,
            "Name",
        );
        if let Some(name) = committed.filter(|name| !name.is_empty()) {
            commands.push(RenameBand {
                node,
                band: selected.id,
                name,
            });
        }
    });
}

/// Adds a band to `node`, at `center_in_hertz` (1 kHz when `None`), selected at once.
fn add_band(
    node: NodeId,
    center_in_hertz: Option<f64>,
    memory: &mut Memory,
    errors: &mut Errors,
    commands: &mut CommandQueue,
) {
    match new_band_id() {
        Ok(band) => {
            commands.push(AddBand {
                node,
                name: None,
                center_in_hertz,
                band: Some(band),
            });
            (memory.selected, memory.added) = (Some(band), Some(band));
        }
        Err(error) => errors.report(error, Some(Location::Nodes(vec![node]))),
    }
}

/// Whether a band of `shown` may be removed: not the last, as `audio_levels.remove_band` refuses.
fn may_remove(shown: &[ShownBand]) -> Enabled {
    Enabled::when(
        shown.len() > 1,
        "Audio Levels keeps at least one band: delete the node instead",
    )
}

/// The inputs the Inspector hides under the band editor: the center and the width of each band
/// but `selected`.
pub(super) fn hidden_inputs(
    bands: &AudioBands,
    selected: Option<BandId>,
) -> Result<BTreeSet<SlotId>> {
    let mut hidden = BTreeSet::new();
    for band in bands
        .bands()
        .iter()
        .filter(|band| Some(band.id) != selected)
    {
        hidden.insert(band.center_id()?);
        hidden.insert(band.width_id()?);
    }
    Ok(hidden)
}

/// The bands of `node`, at the values their inputs take.
fn shown_bands(node: &ProjectedNode, bands: &AudioBands) -> Result<Vec<ShownBand>> {
    let number = |slot: &SlotId, stored: f64| -> f64 {
        let taken = (node.derived().scene_input(input_id(slot.as_str())))
            .and_then(|input| node.input_values().slot_value_or_default(input));
        match taken.as_ref().map(|(value, _)| value.as_ref()) {
            Some(Value::Frequency(FrequencyValue(number)) | Value::Number(NumberValue(number))) => {
                *number
            }
            // Its interface not read yet: what the band was made with.
            _ => stored,
        }
    };
    (bands.bands().iter())
        .map(|band| {
            let (center_slot, width_slot) = (band.center_id()?, band.width_id()?);
            Ok(ShownBand {
                id: band.id,
                name: band.name.clone(),
                center_in_hertz: number(&center_slot, band.center_in_hertz.0),
                width_in_octaves: number(&width_slot, band.width_in_octaves.0),
                center_slot,
                width_slot,
            })
        })
        .collect()
}

/// Keeps a band always selected: the one that took the place of the one selected when it is gone -
/// the one before when it was the last - or the first when none was yet.
fn keep_a_band_selected(shown: &[ShownBand], memory: &mut Memory) {
    let is_shown = |band: BandId| shown.iter().any(|shown| shown.id == band);
    if (memory.selected)
        .is_some_and(|selected| is_shown(selected) || memory.added == Some(selected))
    {
        return;
    }
    let index = memory.selected_index.min(shown.len().saturating_sub(1));
    memory.selected = shown.get(index).map(|band| band.id);
}

/// Where the bands are drawn: a lane each, from the top, over Spectrum's axis.
struct Lanes {
    rect: Rect,
    count: usize,
    axis: AxisMapping,
}

impl Lanes {
    fn lane(&self, index: usize) -> Rect {
        let height = self.rect.height() / self.count.max(1) as f32;
        let top = self.rect.top() + height * index as f32;
        Rect::from_x_y_ranges(self.rect.x_range(), top..=top + height)
    }

    /// The lane at the height of `pos`.
    fn index_at(&self, pos: Pos2) -> Option<usize> {
        let height = self.rect.height() / self.count.max(1) as f32;
        let index = ((pos.y - self.rect.top()) / height).floor();
        (index >= 0.0 && (index as usize) < self.count).then_some(index as usize)
    }

    /// The left and right ends of `band` on the screen.
    fn ends(&self, band: &ShownBand) -> (f32, f32) {
        let (low, high) = band.span_on_axis();
        (self.axis.to_screen(low), self.axis.to_screen(high))
    }

    /// The band whose lane `pos` is in, and what of it `pos` is on; the band with no part when
    /// `pos` is on its lane only.
    fn hit<'b>(&self, shown: &'b [ShownBand], pos: Pos2) -> Option<(&'b ShownBand, Option<Part>)> {
        let band = shown.get(self.index_at(pos)?)?;
        let (left, right) = self.ends(band);
        let part = if (pos.x - left).abs() <= GRAB_RADIUS {
            Some(Part::Edge(End::Low))
        } else if (pos.x - right).abs() <= GRAB_RADIUS {
            Some(Part::Edge(End::High))
        } else if left < pos.x && pos.x < right {
            Some(Part::Body)
        } else {
            None
        };
        Some((band, part))
    }
}

/// A faint line and its label at each of [`MARKED_FREQUENCIES`].
fn draw_marked_frequencies(ui: &Ui, lanes: &Lanes) {
    let painter = ui.painter_at(lanes.rect);
    let color = ui.visuals().weak_text_color().gamma_multiply(0.5);
    for (frequency, label) in MARKED_FREQUENCIES {
        let x = lanes.axis.to_screen(spectrum_position(frequency));
        painter.vline(x, lanes.rect.y_range(), Stroke::new(1.0, color));
        painter.text(
            pos2(x + 2.0, lanes.rect.bottom() - 2.0),
            Align2::LEFT_BOTTOM,
            label,
            FontId::proportional(10.0),
            color,
        );
    }
}

/// Each band as a coloured range in its lane, its name on it, the selected one outlined.
fn draw_bands(ui: &Ui, lanes: &Lanes, shown: &[ShownBand], selected: Option<BandId>) {
    let painter = ui.painter_at(lanes.rect);
    let text_color = ui.visuals().strong_text_color();
    for (index, band) in shown.iter().enumerate() {
        let lane = lanes.lane(index).shrink2(vec2(0.0, 1.0));
        let (left, right) = lanes.ends(band);
        let range = Rect::from_x_y_ranges(left..=right, lane.y_range());
        let color = band_color(index);
        let is_selected = selected == Some(band.id);
        let fill_alpha = if is_selected { 0.45 } else { 0.25 };
        painter.rect_filled(range, 2.0, color.gamma_multiply(fill_alpha));
        let stroke = Stroke::new(if is_selected { 2.0 } else { 1.0 }, color);
        painter.rect_stroke(range, 2.0, stroke, egui::StrokeKind::Inside);
        let name_at = pos2(left.max(lanes.rect.left()) + 4.0, lane.center().y);
        painter.text(
            name_at,
            Align2::LEFT_CENTER,
            &band.name,
            FontId::proportional(11.0),
            text_color,
        );
    }
}

/// The colour of the band at `index`: hues a golden angle apart, so neighbours differ.
fn band_color(index: usize) -> Color32 {
    let hue = (index as f32 * 0.618_034).fract();
    egui::ecolor::Hsva::new(hue, 0.65, 0.95, 1.0).into()
}

/// A click selects the band under it; a double click where a lane's band is not adds a band
/// there, selected.
fn select_and_add(
    response: &Response,
    lanes: &Lanes,
    shown: &[ShownBand],
    node: NodeId,
    memory: &mut Memory,
    errors: &mut Errors,
    commands: &mut CommandQueue,
) {
    let Some(pointer) = response.interact_pointer_pos() else {
        return;
    };
    let hit = lanes.hit(shown, pointer);
    if response.double_clicked() {
        if let Some((_, None)) | None = hit {
            let center = spectrum_frequency_in_hertz(lanes.axis.to_data(pointer.x));
            add_band(node, Some(center), memory, errors, commands);
        }
    } else if response.clicked()
        && let Some((band, Some(_))) = hit
    {
        memory.selected = Some(band.id);
    }
}

/// What a drag sets: the values of a band's inputs no wire feeds.
struct BandEdits<'a> {
    node: NodeId,
    wired: &'a BTreeSet<InputId>,
}

impl BandEdits<'_> {
    fn is_wired(&self, slot: &SlotId) -> bool {
        self.wired.contains(&input_id(slot.as_str()))
    }

    /// What a drag of `band` pressed on `part` sets; `None` when a wire feeds it.
    fn target(&self, band: &ShownBand, part: Part) -> Option<DragTarget> {
        match part {
            Part::Body if !self.is_wired(&band.center_slot) => Some(DragTarget::Center {
                at_press_in_hertz: band.center_in_hertz,
            }),
            Part::Edge(_) if self.is_wired(&band.width_slot) => None,
            Part::Edge(_) if self.is_wired(&band.center_slot) => Some(DragTarget::Width),
            Part::Edge(end) => {
                let (low, high) = band.span_in_hertz();
                let kept_in_hertz = match end {
                    End::Low => high,
                    End::High => low,
                };
                Some(DragTarget::Span { end, kept_in_hertz })
            }
            Part::Body => None,
        }
    }

    fn set_span_command(&self, band: BandId, (low, high): (f64, f64)) -> SetBandSpan {
        SetBandSpan {
            node: self.node,
            band,
            low_in_hertz: low,
            high_in_hertz: high,
        }
    }

    fn set_slot_command(&self, slot: &SlotId, value: Value) -> graph::SetSlotValue {
        graph::SetSlotValue {
            holder: self.node.into(),
            slot: slot.clone(),
            value: Some(value),
        }
    }

    /// The end of the undo entry of a drag of `band` setting `target`.
    fn end_entry(&self, band: &ShownBand, target: DragTarget) -> Option<history::EndEntry> {
        let slot = match target {
            DragTarget::Center { .. } => &band.center_slot,
            DragTarget::Width => &band.width_slot,
            DragTarget::Span { .. } => {
                return Some(history::EndEntry {
                    key: SetBandSpan::coalesce_key(self.node, band.id),
                });
            }
        };
        let address = ValueAddress::Input {
            holder: self.node.into(),
            slot: slot.clone(),
        };
        address.coalesce_key().map(|key| history::EndEntry { key })
    }
}

/// A band's body dragged moves its center, an edge that edge, the other staying where it is
/// (`audio_levels.set_band_span`); a pressed band is selected. A value a wire feeds stays: an edge
/// of a band whose center is wired resizes it about its center. A command per frame, closed by one
/// `history.end_entry` on release: one undo entry per drag, recompiling nothing.
fn drag_band(
    ui: &Ui,
    response: &Response,
    lanes: &Lanes,
    shown: &[ShownBand],
    edits: &BandEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) {
    if response.drag_started() {
        memory.drag = None;
        if let Some(origin) = ui.input(|input| input.pointer.press_origin())
            && let Some((band, Some(part))) = lanes.hit(shown, origin)
        {
            memory.selected = Some(band.id);
            memory.drag = (edits.target(band, part)).map(|target| Drag {
                band: band.id,
                target,
                press_x: origin.x,
            });
        }
    }
    let dragged = memory.drag.and_then(|drag| {
        let band = shown.iter().find(|band| band.id == drag.band)?;
        Some((drag, band))
    });
    let Some((drag, band)) = dragged else {
        return;
    };
    if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let frequency = || spectrum_frequency_in_hertz(lanes.axis.to_data(pointer.x));
        match drag.target {
            DragTarget::Center { at_press_in_hertz } => {
                let shift = f64::from(pointer.x - drag.press_x) * lanes.axis.data_per_point();
                let position = (spectrum_position(at_press_in_hertz) + shift).clamped(0.0, 1.0);
                let center =
                    Value::Frequency(FrequencyValue(spectrum_frequency_in_hertz(position)));
                commands.push(edits.set_slot_command(&band.center_slot, center));
            }
            DragTarget::Width => {
                let width = (2.0 * (frequency() / band.center_in_hertz).log2().abs())
                    .max(MIN_WIDTH_IN_OCTAVES);
                let width = Value::Number(NumberValue(width));
                commands.push(edits.set_slot_command(&band.width_slot, width));
            }
            DragTarget::Span { end, kept_in_hertz } => {
                let span = dragged_span(end, kept_in_hertz, frequency());
                commands.push(edits.set_span_command(band.id, span));
            }
        }
    }
    if response.drag_stopped() {
        if let Some(end_entry) = edits.end_entry(band, drag.target) {
            commands.push(end_entry);
        }
        memory.drag = None;
    }
}

/// The span of a band once its edge `end` is dragged to `frequency`, its other edge kept at
/// `kept_in_hertz`, the band never narrower than [`MIN_WIDTH_IN_OCTAVES`]: an edge dragged past the
/// other stops short of it.
fn dragged_span(end: End, kept_in_hertz: f64, frequency: f64) -> (f64, f64) {
    let least_ratio = 2f64.powf(MIN_WIDTH_IN_OCTAVES);
    match end {
        End::Low => (frequency.min(kept_in_hertz / least_ratio), kept_in_hertz),
        End::High => (kept_in_hertz, frequency.max(kept_in_hertz * least_ratio)),
    }
}

/// A right click on a band opens its menu: remove it, unless it is the last.
fn band_menu(
    response: &Response,
    lanes: &Lanes,
    shown: &[ShownBand],
    node: NodeId,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) {
    if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        memory.menu_on = match lanes.hit(shown, pointer) {
            Some((band, Some(_))) => Some(band.id),
            Some((_, None)) | None => None,
        };
    }
    let Some(band) =
        (memory.menu_on).and_then(|menu_on| shown.iter().find(|band| band.id == menu_on))
    else {
        memory.menu_on = None;
        return;
    };
    context_menu(response, |ui| {
        ui.label(egui::RichText::new(&band.name).strong());
        let button = egui::Button::new(REMOVE_BAND_LABEL);
        if widgets::add_enabled(ui, may_remove(shown), button).clicked() {
            commands.push(RemoveBand {
                node,
                band: band.id,
            });
            ui.close();
        }
    });
}
