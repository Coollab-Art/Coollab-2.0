//! The one widget every number the editor drags is edited with, Blender's
//! number field: drag sideways to move the value from where it was, up or
//! down meanwhile to go faster or slower, a ladder showing the speed; click
//! to type it, as a math expression. A fill shows where the value sits in
//! the range it shows, from the value where the input does nothing. The
//! cursor is hidden while dragging and comes back where it was pressed
//! (`pointer`). See `299-Number Widget.md`.

mod ladder;
mod math;
mod pointer;

pub use math::POINTS_PER_CM;
pub use pointer::install_cursor_guard;

use egui::emath::Numeric;
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{
    Context, CursorIcon, Event, Id, Key, Pos2, Rect, Response, Sense, Stroke, TextEdit, Ui, Widget,
    WidgetInfo, vec2,
};
use math::{LogMapping, fill, fill_anchor, near_zero, speed_multiplier, travel_in_position};
use slots::{Domain, DragSpeed, EditingSpec, ResolvedDomainFit, SoftRange, Step, TypeKind};
use utils::{Clamped, Error, Result, ResultExt, user_error};

/// A number dragged or typed. Edits stay inside `domain` (clamped, or
/// wrapped round a cycle), and a drag inside `range` too, where a typed value
/// may go past it; a value already outside the domain is shown as it is,
/// outlined, and never rewritten until edited.
pub struct NumberWidget<'a, T: Numeric> {
    value: &'a mut T,
    speed: DragSpeed,
    range: SoftRange,
    domain: Option<Domain>,
    identity: Option<f64>,
    step: Option<Step>,
    precision: Option<u8>,
    suffix: &'a str,
    width_in_points: Option<f32>,
}

/// Whether the gesture editing a number ended this frame - a drag released,
/// a typed value committed, a value set at once (by a screen reader or an
/// agent) - closing the undo entry its edits merge into.
pub fn gesture_ended(response: &Response) -> bool {
    response.drag_stopped()
        || response.lost_focus()
        || (response.changed() && !response.dragged() && !response.has_focus())
}

/// A drag in progress, in the widget's memory.
#[derive(Clone, Copy, Debug)]
struct Drag {
    press: Pos2,
    up_in_points: f64,
    position: DragPosition,
    /// The lowest and highest value it reaches.
    value_bounds: (f64, f64),
    /// The same, in the position's unit.
    position_bounds: (f64, f64),
}

/// Where a drag holds the value, apart from snapping: what travel moves.
#[derive(Clone, Copy, Debug)]
enum DragPosition {
    /// The value itself, unsnapped.
    Linear(f64),
    /// A position in decades, which `mapping` turns into a value.
    Logarithmic { position: f64, mapping: LogMapping },
}

/// The text being typed, in the widget's memory, and why the last try did
/// not evaluate.
#[derive(Clone, Debug, Default)]
struct Typing {
    text: String,
    /// What it started from: left as it is, it commits nothing - neither the
    /// value rounded as shown, nor the old value over one set meanwhile
    /// (by an agent).
    initial_text: String,
    refused: Option<Error>,
    focus_requested: bool,
}

impl<'a, T: Numeric> NumberWidget<'a, T> {
    /// Dragged as an input declaring nothing would be.
    pub fn new(value: &'a mut T) -> Self {
        Self {
            value,
            speed: EditingSpec::default().drag_speed(None, kind_of::<T>()),
            range: SoftRange::default(),
            domain: None,
            identity: None,
            step: None,
            precision: None,
            suffix: "",
            width_in_points: None,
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

    /// Twice an interaction's width when none is given.
    pub fn width(self, width_in_points: f32) -> Self {
        Self {
            width_in_points: Some(width_in_points),
            ..self
        }
    }
}

/// The kind a number of `T` is fitted and dragged as.
fn kind_of<T: Numeric>() -> TypeKind {
    if T::INTEGRAL {
        TypeKind::Integer
    } else {
        TypeKind::Number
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
        text.push_str(self.suffix);
        text
    }

    /// `value` with the input's precision, as shown and as typing starts.
    fn formatted_number(&self, value: f64) -> String {
        match self.precision {
            Some(decimals) => format!("{value:.0$}", usize::from(decimals)),
            None if T::INTEGRAL => format!("{value}"),
            None => egui::emath::format_with_decimals_in_range(value, 0..=6),
        }
    }
}

/// A widget with its domain's fit resolved for the frame: a domain holding
/// no value of its kind fits nothing, and the field says so (`unfit`).
struct Field<'w, 'a, T: Numeric> {
    widget: &'w NumberWidget<'a, T>,
    /// The soft range held inside the domain, each end falling back to its.
    shown_range: SoftRange,
    fit: Option<ResolvedDomainFit>,
    unfit: Option<Error>,
    log_mapping: Option<LogMapping>,
}

impl<'w, 'a, T: Numeric> Field<'w, 'a, T> {
    fn new(widget: &'w NumberWidget<'a, T>) -> Self {
        let fit = (widget.domain.as_ref()).map(|domain| domain.default_fit(kind_of::<T>()));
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

    fn start_drag(&self, ui: &Ui, id: Id, press: Pos2, value: f64) {
        let position = match self.log_mapping {
            Some(mapping) => DragPosition::Logarithmic {
                position: mapping.position_of(value),
                mapping,
            },
            None => DragPosition::Linear(value),
        };
        let (low, high) = self.drag_bounds_in_values();
        let in_position =
            |value: f64| (self.log_mapping).map_or(value, |mapping| mapping.position_of(value));
        let drag = Drag {
            press,
            up_in_points: 0.0,
            position,
            value_bounds: (low, high),
            position_bounds: (in_position(low), in_position(high)),
        };
        ui.data_mut(|data| data.insert_temp(id.with("drag"), drag));
        pointer::hide(ui.ctx(), id, press);
    }

    /// The value this frame's travel moves `drag` to; draws the speed's
    /// ladder beside `field`.
    fn continue_drag(&self, ui: &Ui, id: Id, field: Rect, mut drag: Drag) -> f64 {
        let travel = pointer::travel(ui);
        drag.up_in_points -= f64::from(travel.y);
        let multiplier = speed_multiplier(drag.up_in_points);
        let moved = travel_in_position(f64::from(travel.x), self.widget.speed, multiplier);
        let (low, high) = drag.position_bounds;
        // The position itself is held at the bounds, so a drag far past one -
        // or starting past one, a value typed there - turns back at once; a
        // cycle's, unbounded, wraps instead.
        let held = |position: f64| position.clamped(low, high);
        let value = match &mut drag.position {
            DragPosition::Linear(value) => {
                *value = self.fitted(held(*value + moved));
                *value
            }
            DragPosition::Logarithmic { position, mapping } => {
                *position = held(*position + moved);
                mapping.value_at(*position)
            }
        };
        ui.data_mut(|data| data.insert_temp(id.with("drag"), drag));
        ladder::show(ui.ctx(), id, field, drag.press, multiplier);
        self.written_within(value, drag.value_bounds)
    }

    /// The lowest and highest values a drag reaches: the range it shows;
    /// unbounded for a cycle.
    fn drag_bounds_in_values(&self) -> (f64, f64) {
        if (self.widget.domain).is_some_and(|domain| domain.is_periodic()) {
            return (f64::NEG_INFINITY, f64::INFINITY);
        }
        (
            self.shown_range.min().unwrap_or(f64::NEG_INFINITY),
            self.shown_range.max().unwrap_or(f64::INFINITY),
        )
    }

    /// `value` as a drag writes it, on the step nearest it inside `(low,
    /// high)` when there is one: snapping alone could leave the bounds.
    fn written_within(&self, value: f64, (low, high): (f64, f64)) -> f64 {
        let written = self.written(value);
        let Some(step) = self.widget.step else {
            return written;
        };
        let back_inside = if written > high {
            written - step.size()
        } else if written < low {
            written + step.size()
        } else {
            return written;
        };
        if (low..=high).contains(&back_inside) {
            back_inside
        } else {
            written
        }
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
                let (from, to) = (fill.from.min(fill.to), fill.from.max(fill.to));
                let x = |fraction: f64| rect.left() + rect.width() * fraction as f32;
                let fill_rect = Rect::from_x_y_ranges(x(from)..=x(to), rect.y_range());
                // Opaque, so the field's background - darker while hovered
                // or dragged - does not change its colour.
                let color = if fill.past_the_range {
                    let resting = ui.visuals().widgets.inactive.bg_fill;
                    resting.lerp_to_gamma(ui.visuals().warn_fg_color, 0.35)
                } else {
                    ui.visuals().selection.bg_fill
                };
                painter.rect_filled(fill_rect, visuals.corner_radius, color);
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
            egui::TextStyle::Button.resolve(ui.style()),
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

    /// The field being typed into, and the value typed once committed: Enter
    /// or leaving it commits, Escape cancels; an expression that does not
    /// evaluate keeps it open on Enter, framed in the error colour, and is
    /// dropped on leaving.
    fn typing(
        &self,
        ui: &mut Ui,
        id: Id,
        rect: Rect,
        mut typing: Typing,
    ) -> (Option<f64>, Response) {
        let typing_id = id.with("typing");
        let mut response = ui.put(
            rect,
            TextEdit::singleline(&mut typing.text)
                .id(id.with("edit"))
                .horizontal_align(egui::Align::Center)
                .background_color(ui.visuals().extreme_bg_color),
        );
        if let Some(refused) = &typing.refused {
            let frame = Stroke::new(1.5, ui.visuals().error_fg_color);
            ui.painter()
                .rect_stroke(rect, 2.0, frame, egui::StrokeKind::Outside);
            response = response.on_hover_ui(|ui| {
                ui.label(refused.to_string());
            });
        }
        if !typing.focus_requested {
            response.request_focus();
            select_all(ui.ctx(), id.with("edit"), &typing.text);
            typing.focus_requested = true;
        }
        let (escaped, entered) = ui.input(|input| {
            let entered = (input.events.iter()).any(|event| {
                matches!(
                    event,
                    Event::Key {
                        key: Key::Enter,
                        pressed: true,
                        ..
                    }
                )
            });
            (input.key_pressed(Key::Escape), entered)
        });
        if !response.lost_focus() {
            ui.data_mut(|data| data.insert_temp(typing_id, typing));
            return (None, response);
        }
        ui.data_mut(|data| data.remove::<Typing>(typing_id));
        if escaped {
            return (None, response);
        }
        match evaluated(&typing.text) {
            Ok(_) if typing.text == typing.initial_text => (None, response),
            Ok(typed) => {
                let typed = self.typed_written(typed);
                if typed == self.widget.value.to_f64() {
                    return (None, response);
                }
                response.mark_changed();
                (Some(typed), response)
            }
            Err(refused) if entered => {
                typing.refused = Some(refused);
                typing.focus_requested = false;
                ui.data_mut(|data| data.insert_temp(typing_id, typing));
                (None, response)
            }
            Err(_) => (None, response),
        }
    }
}

/// Selects all of `text` in the text edit `edit_id`, so typing replaces it.
fn select_all(ctx: &Context, edit_id: Id, text: &str) {
    let mut state = TextEditState::load(ctx, edit_id).unwrap_or_default();
    let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ctx, edit_id);
}

/// `text` as a math expression (`1e3`, `46/3`, `pi*2`, `sqrt(2)`): the
/// syntax of the Math expression node, read by the same evaluator.
fn evaluated(text: &str) -> Result<f64> {
    let value = meval::eval_str(text.trim())
        .with_context(|| format!("\"{text}\" is no number nor math expression"))?;
    if !value.is_finite() {
        return Err(user_error!("\"{text}\" is not a finite number")
            .fix("type a finite number, or an expression giving one"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::evaluated;

    #[test]
    fn a_typed_expression_is_evaluated() {
        assert_eq!(evaluated("1e3").unwrap(), 1000.0);
        assert!((evaluated("46/3").unwrap() - 46.0 / 3.0).abs() < 1e-12);
        assert!((evaluated(" pi*2 ").unwrap() - std::f64::consts::TAU).abs() < 1e-12);
        assert!(evaluated("1/0").is_err());
        assert!(evaluated("two").is_err());
    }
}
