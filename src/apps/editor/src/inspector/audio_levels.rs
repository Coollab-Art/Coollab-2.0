//! The band editor of an Audio Levels UiNode: the spectrum it hears, rendered by its widget render
//! (`editor_state::widget_renders`, `WidgetOf::Spectrum`) on Spectrum's logarithmic axis, each
//! band drawn over it as the range of frequencies it reads, through the mapping Spectrum's code
//! reads its argument by (`coollab_formats::spectrum_position`), so a band sits over the curve it
//! reads. Each band has a lane of its own, in their order, so a band covering the others (Volume)
//! is grabbed as easily as they are. Dragging a band's body moves its center, dragging an edge
//! moves that edge, the other staying (`audio_levels.set_band_span`): a command per frame, closed
//! by one `history.end_entry` on release, one undo entry per drag recompiling nothing. A click selects a
//! band, a double click on a lane where its band is not adds a band there, "+" adds one at 1 kHz,
//! "-" and a band's right-click menu remove it. Under it, the selected band's name, then its
//! center and width and the shared floor, attack and release (`node.rs`). A band is always
//! selected: the one that took its place once it is gone, else the one before.

use super::keys::{AxisMapping, on_pixels, widget_size};
use crate::command::CommandQueue;
use crate::command::commands::audio_levels::{
    AddBand, RemoveBand, RenameBand, SetBandSpan, new_band_id,
};
use crate::command::commands::{graph, history};
use crate::document::{NodeId, UiNode, ValueAddress, input_id};
use crate::editor_state::{PlotView, WidgetOf, WidgetRenders, WidgetRequest};
use crate::errors::show_error_body;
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
use slots::prelude::{FrequencyValue, NumberValue, Value};
use std::collections::BTreeSet;
use utils::Result;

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
    selected: Option<BandId>,
    /// Where the band selected last was among the bands, whose band, or the one before, is selected
    /// once it is gone.
    selected_index: usize,
    /// The band added by the last double click or "+", until the document holds it: selected
    /// before then, so the selection does not jump away for the frame between.
    added: Option<BandId>,
    drag: Option<Drag>,
    /// The band whose menu is open.
    menu_on: Option<BandId>,
}

#[derive(Clone, Copy)]
struct Drag {
    band: BandId,
    part: Part,
    /// Where the press was, and the band's center then.
    press_x: f32,
    center_in_hertz: f64,
    /// The band's edge that stays where it is while the other is dragged: its lowest and highest
    /// frequencies then, the one of the edge not grabbed.
    span_in_hertz: (f64, f64),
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
        let half = 2f64.powf(self.width_in_octaves / 2.0);
        (self.center_in_hertz / half, self.center_in_hertz * half)
    }

    /// [`Self::span_in_hertz`] as positions on Spectrum's axis.
    fn span(&self) -> (f64, f64) {
        let (low, high) = self.span_in_hertz();
        (spectrum_position(low), spectrum_position(high))
    }
}

/// The spectrum `node`, the Audio Levels UiNode `id`, hears, its `bands` over it, edited as the
/// module says, then the selected band's name. Returns the band selected, whose inputs the
/// Inspector shows.
pub(super) fn band_editor(
    ui: &mut Ui,
    (id, node): (NodeId, &UiNode),
    bands: &AudioBands,
    wired: &BTreeSet<InputId>,
    widget_renders: &mut WidgetRenders,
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
    let failure = (widget_renders.show(WidgetOf::Spectrum(id), request)).paint(&painter, rect);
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
    select_and_add(&response, &lanes, &shown, id, &mut memory, commands)?;
    drag(ui, &response, &lanes, &shown, &edits, &mut memory, commands);
    menu(&response, &lanes, &shown, id, &mut memory, commands);
    if let Some(failure) = failure {
        ui.vertical(|ui| show_error_body(ui, &failure));
    }

    let selected =
        (memory.selected).and_then(|selected| shown.iter().find(|band| band.id == selected));
    ui.horizontal(|ui| -> Result<()> {
        if icon_button(ui, Enabled::Yes, regular::PLUS, ADD_BAND_LABEL)
            .on_hover_text(ADD_BAND_LABEL)
            .clicked()
        {
            let band = new_band_id()?;
            commands.push(AddBand {
                node: id,
                name: None,
                center_in_hertz: None,
                band: Some(band),
            });
            (memory.selected, memory.added) = (Some(band), Some(band));
        }
        if let Some(selected) = selected {
            if icon_button(ui, may_remove(&shown), regular::MINUS, REMOVE_BAND_LABEL)
                .on_hover_text(REMOVE_BAND_LABEL)
                .clicked()
            {
                commands.push(RemoveBand {
                    node: id,
                    band: selected.id,
                });
            }
            let draft_id = egui::Id::unique(("band_name", id, selected.id));
            let (_, committed) = widgets::text_field_committed_on_blur(
                ui,
                draft_id,
                &selected.name,
                widgets::Lines::One,
                "Name",
            );
            if let Some(name) = committed.filter(|name| !name.is_empty()) {
                commands.push(RenameBand {
                    node: id,
                    band: selected.id,
                    name,
                });
            }
        }
        Ok(())
    })
    .inner?;
    if let Some(index) =
        (memory.selected).and_then(|selected| shown.iter().position(|band| band.id == selected))
    {
        memory.selected_index = index;
    }
    let selected = memory.selected;
    ui.data_mut(|data| data.insert_temp(memory_id, memory));
    Ok(selected)
}

/// Whether a band of `shown` may be removed: not the last, as `audio_levels.remove_band` refuses.
fn may_remove(shown: &[ShownBand]) -> Enabled {
    Enabled::when(
        shown.len() > 1,
        "Audio Levels keeps at least one band: delete the node instead",
    )
}

/// The inputs the Inspector shows under the band editor: the center and the width of `selected`,
/// and every input not a band's.
pub(super) fn shown_inputs(
    bands: &AudioBands,
    selected: Option<BandId>,
) -> Result<impl Fn(&SlotId) -> bool> {
    let mut hidden = BTreeSet::new();
    for band in bands
        .bands()
        .iter()
        .filter(|band| Some(band.id) != selected)
    {
        hidden.insert(band.center_id()?);
        hidden.insert(band.width_id()?);
    }
    Ok(move |slot: &SlotId| !hidden.contains(slot))
}

/// The bands of `node`, at the values their inputs take.
fn shown_bands(node: &UiNode, bands: &AudioBands) -> Result<Vec<ShownBand>> {
    let number = |slot: &SlotId, stored: f64| -> f64 {
        let taken = (node.scene_input(input_id(slot.as_str())))
            .and_then(|input| node.slot_value_or_default(input));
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

/// Selects the band that took the place of the one selected when it is gone - the one before when
/// it was the last - or the first when none was yet.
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
        let (low, high) = band.span();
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
    commands: &mut CommandQueue,
) -> Result<()> {
    let Some(pointer) = response.interact_pointer_pos() else {
        return Ok(());
    };
    let hit = lanes.hit(shown, pointer);
    if response.double_clicked() {
        if let Some((_, None)) | None = hit {
            let band = new_band_id()?;
            let position = lanes.axis.to_data(pointer.x);
            commands.push(AddBand {
                node,
                name: None,
                center_in_hertz: Some(spectrum_frequency_in_hertz(position)),
                band: Some(band),
            });
            (memory.selected, memory.added) = (Some(band), Some(band));
        }
    } else if response.clicked()
        && let Some((band, Some(_))) = hit
    {
        memory.selected = Some(band.id);
    }
    Ok(())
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

    fn set_span(&self, band: BandId, (low, high): (f64, f64)) -> SetBandSpan {
        SetBandSpan {
            node: self.node,
            band,
            low_in_hertz: low,
            high_in_hertz: high,
        }
    }

    fn set(&self, slot: &SlotId, value: Value) -> graph::SetSlotValue {
        graph::SetSlotValue {
            node: self.node,
            slot: slot.clone(),
            value: Some(value),
        }
    }

    /// The end of the undo entry of the drags of `slot`.
    fn end_entry(&self, slot: &SlotId) -> Option<history::EndEntry> {
        let address = ValueAddress::NodeInput {
            node: self.node,
            slot: slot.clone(),
        };
        address.coalesce_key().map(|key| history::EndEntry { key })
    }
}

/// A band's body dragged moves its center, an edge that edge, the other kept; each pressed band
/// is selected. A value a wire feeds stays: an edge of a band whose center is wired resizes it
/// about its center.
fn drag(
    ui: &Ui,
    response: &Response,
    lanes: &Lanes,
    shown: &[ShownBand],
    edits: &BandEdits,
    memory: &mut Memory,
    commands: &mut CommandQueue,
) {
    if response.drag_started()
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
        && let Some((band, Some(part))) = lanes.hit(shown, origin)
    {
        memory.selected = Some(band.id);
        memory.drag = Some(Drag {
            band: band.id,
            part,
            press_x: origin.x,
            center_in_hertz: band.center_in_hertz,
            span_in_hertz: band.span_in_hertz(),
        });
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
        match drag.part {
            Part::Body if !edits.is_wired(&band.center_slot) => {
                let shift = f64::from(pointer.x - drag.press_x) * lanes.axis.data_per_point();
                let position = (spectrum_position(drag.center_in_hertz) + shift).clamp(0.0, 1.0);
                let center =
                    Value::Frequency(FrequencyValue(spectrum_frequency_in_hertz(position)));
                commands.push(edits.set(&band.center_slot, center));
            }
            Part::Edge(end) if !edits.is_wired(&band.width_slot) => {
                let frequency = spectrum_frequency_in_hertz(lanes.axis.to_data(pointer.x));
                if edits.is_wired(&band.center_slot) {
                    let width = (2.0 * (frequency / band.center_in_hertz).log2().abs())
                        .max(MIN_WIDTH_IN_OCTAVES);
                    commands.push(edits.set(&band.width_slot, Value::Number(NumberValue(width))));
                } else {
                    commands.push(edits.set_span(drag.band, dragged_span(drag, end, frequency)));
                }
            }
            Part::Body | Part::Edge(_) => {}
        }
    }
    if response.drag_stopped() {
        let end_entry = match drag.part {
            Part::Body => edits.end_entry(&band.center_slot),
            Part::Edge(_) if edits.is_wired(&band.center_slot) => edits.end_entry(&band.width_slot),
            Part::Edge(_) => Some(history::EndEntry {
                key: SetBandSpan::coalesce_key(edits.node, drag.band),
            }),
        };
        if let Some(end_entry) = end_entry {
            commands.push(end_entry);
        }
        memory.drag = None;
    }
}

/// The span of the band `drag` holds once the edge `end` is dragged to `frequency`, the other edge
/// where it was, the band never narrower than [`MIN_WIDTH_IN_OCTAVES`]: an edge dragged past the
/// other stops short of it.
fn dragged_span(drag: Drag, end: End, frequency: f64) -> (f64, f64) {
    let (low, high) = drag.span_in_hertz;
    let least_ratio = 2f64.powf(MIN_WIDTH_IN_OCTAVES);
    match end {
        End::Low => (frequency.min(high / least_ratio), high),
        End::High => (low, frequency.max(low * least_ratio)),
    }
}

/// A right click on a band opens its menu: remove it, unless it is the last.
fn menu(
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
