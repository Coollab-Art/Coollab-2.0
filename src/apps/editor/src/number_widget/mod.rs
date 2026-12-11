//! The one widget every number the editor drags is edited with, Blender's
//! number field: drag sideways to move the value from where it was, up or
//! down meanwhile to go faster or slower, a ladder showing the speed; click
//! to type it, as a math expression. A fill shows where the value sits in
//! the range it shows, from the value where the input does nothing. The
//! cursor is hidden while dragging and comes back where it was pressed
//! (`pointer`). See `299-Number Widget.md`.

mod drag;
mod ladder;
mod math;
mod pointer;
mod typing;

pub use math::POINTS_PER_CM;
pub use pointer::install_cursor_guard;

use drag::Drag;
use egui::emath::Numeric;
use egui::{CursorIcon, Id, Rect, Response, Sense, Stroke, Ui, Widget, WidgetInfo, vec2};
use math::{LogMapping, fill, fill_anchor, near_zero, travel_in_position};
use slots::prelude::DurationValue;
use slots::{Domain, DragSpeed, EditingSpec, ResolvedFit, SoftRange, Step, ValueType};
use typing::Typing;
use utils::{Error, Milliseconds, format_duration};

/// A number dragged or typed. Edits stay inside `domain` (clamped, or
/// wrapped round a cycle), and a drag inside `range` too, where a typed value
/// may go past it - a drag starting there then moves freely on that side; a value
/// already outside the domain is shown as it is, outlined, and never
/// rewritten until edited.
pub struct NumberWidget<'a, T: Numeric> {
    value: &'a mut T,
    speed: DragSpeed,
    range: SoftRange,
    domain: Option<Domain>,
    identity: Option<f64>,
    step: Option<Step>,
    precision: Option<u8>,
    suffix: &'a str,
    shown: Shown,
    width_in_points: Option<f32>,
    text_style: egui::TextStyle,
}

/// Whether the gesture editing a number ended this frame - a drag released,
/// a typed value committed, a value set at once (by a screen reader or an
/// agent) - closing the undo entry its edits merge into.
pub fn gesture_ended(response: &Response) -> bool {
    response.drag_stopped()
        || response.lost_focus()
        || (response.changed() && !response.dragged() && !response.has_focus())
}

impl<'a, T: Numeric> NumberWidget<'a, T> {
    /// Dragged as an input declaring nothing would be.
    pub fn new(value: &'a mut T) -> Self {
        Self {
            value,
            speed: EditingSpec::default().drag_speed(None, value_type_of::<T>()),
            range: SoftRange::default(),
            domain: None,
            identity: None,
            step: None,
            precision: None,
            suffix: "",
            shown: Shown::AsIs,
            width_in_points: None,
            text_style: egui::TextStyle::Button,
        }
    }

    pub fn speed(self, speed: DragSpeed) -> Self {
        Self { speed, ..self }
    }

    /// The soft range: held inside the domain, each end falling back to the
    /// domain's, it is the range shown - a fill across it when both ends are
    /// there - and the one a drag stays inside.
    pub fn range(self, range: SoftRange) -> Self {
        Self { range, ..self }
    }

    pub fn domain(self, domain: Option<Domain>) -> Self {
        Self { domain, ..self }
    }

    /// Where the input leaves what it acts on unchanged: where the fill starts.
    pub fn identity(self, identity: Option<f64>) -> Self {
        Self { identity, ..self }
    }

    pub fn step(self, step: Option<Step>) -> Self {
        Self { step, ..self }
    }

    pub fn precision(self, precision: Option<u8>) -> Self {
        Self { precision, ..self }
    }

    pub fn suffix(self, suffix: &'a str) -> Self {
        Self { suffix, ..self }
    }

    /// Shown and typed as `shown` says - in percent, 0.9 as 90%, the precision counting the
    /// decimals shown; a screen reader's or an agent's numeric value stays the stored fraction.
    pub fn shown(self, shown: Shown) -> Self {
        Self { shown, ..self }
    }

    /// Twice an interaction's width when none is given.
    pub fn width(self, width_in_points: f32) -> Self {
        Self {
            width_in_points: Some(width_in_points),
            ..self
        }
    }

    /// Every character as wide: for a value that changes on its own, whose digits would shift
    /// with each change otherwise.
    pub fn monospace(self) -> Self {
        Self {
            text_style: egui::TextStyle::Monospace,
            ..self
        }
    }
}

// TODO(Editor) A length shown in a unit the user picks, as a percentage is in percent: in
// pixels of the render size in 2D (`slots::pixels_per_scene_unit`), in centimeters or millimeters
// in 3D; held in the dimension's one unit whatever it shows.
/// How a number is shown and typed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shown {
    AsIs,
    /// In percent, 0.9 as 90%: a percentage of a range or an opacity, stored as a fraction.
    InPercent,
    /// A duration in seconds, shown in days, hours, minutes and seconds (`13m 41s`), its
    /// milliseconds as it says, and typed with units (`2m 30`, `utils::parse_duration`).
    AsDuration(Milliseconds),
}

impl Shown {
    /// As a number of `value_type` is: in percent for a percentage of a range or an opacity
    /// (`ValueType::fraction_range`), as is for any other ValueType or an unknown one.
    pub fn of(value_type: Option<ValueType>) -> Self {
        match value_type.and_then(ValueType::fraction_range) {
            Some(_) => Shown::InPercent,
            None => Shown::AsIs,
        }
    }

    /// `value` as shown: 0.9 as 90 in percent.
    pub fn shown_of(self, value: f64) -> f64 {
        match self {
            Shown::InPercent => value * 100.0,
            Shown::AsIs | Shown::AsDuration(_) => value,
        }
    }

    /// The value `shown` shows: 90 in percent as 0.9.
    pub fn value_of(self, shown: f64) -> f64 {
        match self {
            Shown::InPercent => shown / 100.0,
            Shown::AsIs | Shown::AsDuration(_) => shown,
        }
    }

    /// What follows a number shown: `%` in percent.
    pub fn suffix(self) -> &'static str {
        match self {
            Shown::InPercent => "%",
            Shown::AsIs | Shown::AsDuration(_) => "",
        }
    }

    /// `value` as a label reads it: "90%" in percent, rounded off the float noise `* 100` leaves
    /// (0.07 * 100 being 7.000000000000001).
    pub fn format(self, value: f64) -> String {
        let number = match self {
            Shown::InPercent => {
                egui::emath::format_with_decimals_in_range(self.shown_of(value), 0..=4)
            }
            Shown::AsIs => value.to_string(),
            Shown::AsDuration(milliseconds) => {
                format_duration(DurationValue::from_seconds_f64(value).0, milliseconds)
            }
        };
        format!("{number}{}", self.suffix())
    }
}

/// The ValueType a number of `T` is fitted and dragged as.
fn value_type_of<T: Numeric>() -> ValueType {
    if T::INTEGRAL {
        ValueType::Integer
    } else {
        ValueType::Number
    }
}

impl<T: Numeric> Widget for NumberWidget<'_, T> {
    fn ui(self, ui: &mut Ui) -> Response {
        let width = (self.width_in_points).unwrap_or(2.0 * ui.spacing().interact_size.x);
        let (id, rect) = ui.allocate_space(vec2(width, ui.spacing().interact_size.y));
        let before = self.value.to_f64();
        let (value, response) = {
            let field = Field::new(&self);
            match ui.data(|data| data.get_temp::<Typing>(id.with("typing"))) {
                Some(typing) => {
                    let (typed, response) = field.typing(ui, id, rect, typing);
                    (typed.unwrap_or(before), response)
                }
                None => field.shown(ui, id, rect, before),
            }
        };
        if value != before {
            *self.value = T::from_f64(value);
        }
        response
    }
}

impl<T: Numeric> NumberWidget<'_, T> {
    /// `value` as the field shows it, suffixed.
    fn formatted_with_suffix(&self, value: f64) -> String {
        let mut text = self.formatted_number(value);
        text.push_str(self.shown.suffix());
        text.push_str(self.suffix);
        text
    }

    /// `value` with the input's precision, as shown and as typing starts: in percent where it
    /// is shown so, without the `%`.
    fn formatted_number(&self, value: f64) -> String {
        if let Shown::AsDuration(milliseconds) = self.shown {
            return format_duration(DurationValue::from_seconds_f64(value).0, milliseconds);
        }
        let value = self.shown.shown_of(value);
        match self.precision {
            Some(decimals) => format!("{value:.0$}", usize::from(decimals)),
            None if T::INTEGRAL => format!("{value}"),
            None => egui::emath::format_with_decimals_in_range(value, 0..=6),
        }
    }
}

/// A widget with its domain's fit resolved for the frame: a domain holding
/// no value of its ValueType fits nothing, and the field says so (`unfit`).
struct Field<'w, 'a, T: Numeric> {
    widget: &'w NumberWidget<'a, T>,
    /// The soft range held inside the domain, each end falling back to its.
    shown_range: SoftRange,
    fit: Option<ResolvedFit>,
    unfit: Option<Error>,
    log_mapping: Option<LogMapping>,
}

impl<'w, 'a, T: Numeric> Field<'w, 'a, T> {
    fn new(widget: &'w NumberWidget<'a, T>) -> Self {
        let fit = (widget.domain.as_ref()).map(|domain| domain.default_fit(value_type_of::<T>()));
        let (fit, unfit) = match fit.transpose() {
            Ok(fit) => (fit, None),
            Err(error) => (None, Some(error)),
        };
        let shown_range = widget.range.within(widget.domain.as_ref());
        let log_mapping = match widget.speed {
            DragSpeed::Logarithmic { decades_per_cm } => Some(LogMapping::new(
                near_zero(widget.step.map(Step::size), &shown_range),
                decades_per_cm,
            )),
            DragSpeed::Linear { .. } => None,
        };
        Self {
            widget,
            shown_range,
            fit,
            unfit,
            log_mapping,
        }
    }

    fn fitted(&self, value: f64) -> f64 {
        self.fit.map_or(value, |fit| fit.fitted(value))
    }

    /// `value` as a drag writes it: on the step, then as a typed value is.
    fn written(&self, value: f64) -> f64 {
        let snapped = (self.widget.step).map_or(value, |step| step.snapped(self.fitted(value)));
        self.typed_written(snapped)
    }

    /// `value` as a typed one is written: inside the domain, a whole number
    /// for an integer, but not snapped - a typed value is taken as typed.
    fn typed_written(&self, value: f64) -> f64 {
        let value = self.fitted(value);
        if T::INTEGRAL { value.round() } else { value }
    }

    /// The field shown, not typed into: the value its interactions leave,
    /// from `before`, and its response.
    fn shown(&self, ui: &mut Ui, id: Id, rect: Rect, before: f64) -> (f64, Response) {
        let mut response = ui.interact(rect, id, Sense::click_and_drag());
        let value = self.edited(ui, &response, before);
        if value != before {
            response.mark_changed();
        }
        response = response.on_hover_cursor(CursorIcon::ResizeHorizontal);
        if let Some(unfit) = &self.unfit {
            response = response.on_hover_ui(|ui| {
                ui.label(unfit.to_string());
            });
        }
        self.paint(ui, &response, value);
        self.describe(ui, &response, value);
        (value, response)
    }

    /// The value this frame's interactions leave, from `value`: a screen
    /// reader's or an agent's requests, a drag, a click opening the typing.
    fn edited(&self, ui: &Ui, response: &Response, value: f64) -> f64 {
        let id = response.id;
        let mut value = self.accessibility_requests(ui, id, value);
        let drag_id = id.with("drag");
        if response.drag_started()
            && let Some(press) = ui.input(|input| input.pointer.press_origin())
        {
            self.start_drag(ui, id, press, value);
        }
        if response.dragged()
            && let Some(drag) = ui.data(|data| data.get_temp::<Drag>(drag_id))
        {
            value = self.continue_drag(ui, id, response.rect, drag);
        }
        if response.drag_stopped() {
            ui.data_mut(|data| data.remove::<Drag>(drag_id));
            pointer::restore(ui.ctx());
        }
        if (response.clicked() || response.double_clicked()) && !response.dragged() {
            let text = self.widget.formatted_number(value);
            let typing = Typing {
                initial_text: text.clone(),
                text,
                ..Typing::default()
            };
            ui.data_mut(|data| data.insert_temp(id.with("typing"), typing));
            ui.ctx().request_repaint();
        }
        value
    }

    /// `value` after this frame's screen reader or agent requests: a value
    /// set, or steps up or down - each the step, else a cm of drag.
    fn accessibility_requests(&self, ui: &Ui, id: Id, value: f64) -> f64 {
        use egui::accesskit::{Action, ActionData};
        let (set, steps) = ui.input(|input| {
            let set = (input.accesskit_action_requests(id, Action::SetValue))
                .filter_map(|request| match request.data {
                    Some(ActionData::NumericValue(set)) => Some(set),
                    _ => None,
                })
                .last();
            let steps = input.num_accesskit_action_requests(id, Action::Increment) as f64
                - input.num_accesskit_action_requests(id, Action::Decrement) as f64;
            (set, steps)
        });
        let value = set.map_or(value, |set| self.written(set));
        if steps == 0.0 {
            return value;
        }
        let a_cm = travel_in_position(POINTS_PER_CM, self.widget.speed, 1.0);
        self.written(match (self.widget.step, self.log_mapping) {
            (Some(step), _) => value + steps * step.size(),
            (None, Some(mapping)) => mapping.value_at(mapping.position_of(value) + steps * a_cm),
            (None, None) => value + steps * a_cm,
        })
    }

    fn paint(&self, ui: &Ui, response: &Response, value: f64) {
        let visuals = ui.style().interact(response);
        let rect = response.rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, visuals.corner_radius, visuals.bg_fill);
        if let Some(range) = self.shown_range.both_ends() {
            let periodic = (self.widget.domain).is_some_and(|domain| domain.is_periodic());
            let logarithmic = self.log_mapping.is_some();
            let anchor = fill_anchor(self.widget.identity, range, logarithmic, periodic);
            if let Some(fill) = fill(value, anchor, range, logarithmic) {
                let x = |fraction: f64| rect.left() + rect.width() * fraction as f32;
                let (anchor, end) = (x(fill.from), x(fill.to));
                let fill_rect =
                    Rect::from_x_y_ranges(anchor.min(end)..=anchor.max(end), rect.y_range());
                // A fill too narrow for its rounded corners would get them
                // squeezed: it is a slice of one wide enough instead, cut at
                // the value's end, so at the frame's edge it follows the
                // frame's rounding.
                let radius = f32::from(visuals.corner_radius.nw);
                let shape_end =
                    anchor + (end - anchor).signum() * (end - anchor).abs().max(2.0 * radius);
                let shape_rect = Rect::from_x_y_ranges(
                    anchor.min(shape_end)..=anchor.max(shape_end),
                    rect.y_range(),
                );
                // Opaque, so the field's background - darker while hovered
                // or dragged - does not change its colour.
                let color = if fill.past_the_range {
                    let resting = ui.visuals().widgets.inactive.bg_fill;
                    resting.lerp_to_gamma(ui.visuals().warn_fg_color, 0.35)
                } else {
                    ui.visuals().selection.bg_fill
                };
                (painter.with_clip_rect(fill_rect)).rect_filled(
                    shape_rect,
                    visuals.corner_radius,
                    color,
                );
            }
        }
        let stroke = if self.unfit.is_some() {
            Stroke::new(1.5, ui.visuals().error_fg_color)
        } else if self.fitted(value) != value {
            Stroke::new(1.5, ui.visuals().warn_fg_color)
        } else if response.hovered() || response.dragged() {
            Stroke::new(1.0, visuals.fg_stroke.color)
        } else {
            // Always outlined: an interactive widget's resting stroke is
            // transparent in egui's themes, which would leave a field with no
            // fill looking like a label.
            ui.visuals().widgets.noninteractive.bg_stroke
        };
        painter.rect_stroke(
            rect,
            visuals.corner_radius,
            stroke,
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            self.widget.formatted_with_suffix(value),
            self.widget.text_style.resolve(ui.style()),
            visuals.text_color(),
        );
    }

    /// What a screen reader, an agent and the tests read and do with it.
    fn describe(&self, ui: &Ui, response: &Response, value: f64) {
        response.widget_info(|| WidgetInfo::drag_value(ui.is_enabled(), value));
        ui.ctx().accesskit_node_builder(response.id, |builder| {
            use egui::accesskit::Action;
            builder.add_action(Action::SetValue);
            builder.add_action(Action::Increment);
            builder.add_action(Action::Decrement);
            builder.clear_label();
            builder.set_value(self.widget.formatted_with_suffix(value));
        });
    }
}
