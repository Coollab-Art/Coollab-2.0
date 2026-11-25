//! The one widget every number the editor drags is edited with, Blender's
//! number field: drag sideways to move the value from where it was, up or
//! down meanwhile to go faster or slower, a ruler showing the speed; click
//! to type it, as a math expression. A fill shows where the value sits in
//! the range it shows, from the value where the input does nothing. The
//! cursor is hidden while dragging and comes back where it was pressed
//! (`pointer`).

mod math;
mod pointer;
mod ruler;

pub use pointer::install_guard;

use egui::emath::Numeric;
use egui::{
    Color32, CursorIcon, Event, Id, Key, Pos2, Response, Sense, Stroke, TextEdit, Ui, Widget,
    WidgetInfo, vec2,
};
use math::{LogMapping, POINTS_PER_CM, fill, fill_anchor, near_zero, position_travel, speed_multiplier};
use ruler::RulerScale;
use slots::{Domain, DragSpeed, SoftRange, Step, TypeKind};

/// A number dragged or typed. Edits stay inside `domain` (clamped, or
/// wrapped round a cycle); a value already outside it is shown as it is,
/// outlined, and never rewritten until edited.
pub struct NumberWidget<'a, T: Numeric> {
    value: &'a mut T,
    speed: DragSpeed,
    range: SoftRange,
    domain: Option<Domain>,
    identity: Option<f64>,
    step: Option<Step>,
    precision: Option<u8>,
    suffix: String,
}

/// A drag in progress, in the widget's memory.
#[derive(Clone, Copy, Debug)]
struct Drag {
    press: Pos2,
    /// The value unsnapped on a linear scale, the position on a logarithmic
    /// one: what travel moves, snapped only when written.
    position: f64,
    /// Points travelled up since the press (down negative).
    up: f64,
    mapping: Option<LogMapping>,
}

/// The text being typed, in the widget's memory, and why the last try did
/// not evaluate.
#[derive(Clone, Debug, Default)]
struct Typing {
    text: String,
    refused: Option<String>,
    focused_once: bool,
}

impl<'a, T: Numeric> NumberWidget<'a, T> {
    pub fn new(value: &'a mut T) -> Self {
        Self {
            value,
            speed: DragSpeed::Linear {
                per_cm: if T::INTEGRAL { 1.0 } else { 0.1 },
            },
            range: SoftRange::default(),
            domain: None,
            identity: None,
            step: None,
            precision: None,
            suffix: String::new(),
        }
    }

    pub fn speed(self, speed: DragSpeed) -> Self {
        Self { speed, ..self }
    }

    /// The range it shows: a fill across it when both ends are there.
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

    pub fn suffix(self, suffix: impl Into<String>) -> Self {
        Self {
            suffix: suffix.into(),
            ..self
        }
    }

    fn kind() -> TypeKind {
        if T::INTEGRAL {
            TypeKind::Integer
        } else {
            TypeKind::Number
        }
    }

    /// `value` as the widget writes it: inside the domain, on the step, a
    /// whole number for an integer.
    fn written(&self, value: f64) -> f64 {
        let value = self.fitted(value);
        let value = match self.step {
            Some(step) => self.fitted(step.snapped(value)),
            None => value,
        };
        if T::INTEGRAL { value.round() } else { value }
    }

    fn fitted(&self, value: f64) -> f64 {
        match &self.domain {
            Some(domain) => domain.fitted(value, Self::kind()).unwrap_or(value),
            None => value,
        }
    }

    fn is_logarithmic(&self) -> bool {
        matches!(self.speed, DragSpeed::Logarithmic { .. })
    }

    fn formatted(&self, value: f64) -> String {
        let number = match self.precision {
            Some(decimals) => format!("{value:.0$}", usize::from(decimals)),
            None if T::INTEGRAL => format!("{value}"),
            None => egui::emath::format_with_decimals_in_range(value, 0..=6),
        };
        format!("{number}{}", self.suffix)
    }
}

impl<T: Numeric> Widget for NumberWidget<'_, T> {
    fn ui(self, ui: &mut Ui) -> Response {
        let height = ui.spacing().interact_size.y;
        let width = ui.available_width().max(ui.spacing().interact_size.x);
        let (id, rect) = ui.allocate_space(vec2(width, height));
        let typing_id = id.with("typing");
        if let Some(typing) = ui.data(|data| data.get_temp::<Typing>(typing_id)) {
            return self.typing(ui, id, rect, typing);
        }
        let mut response = ui.interact(rect, id, Sense::click_and_drag());
        let before = self.value.to_f64();
        let mut value = before;

        ui.input(|input| {
            use egui::accesskit::{Action, ActionData};
            for request in input.accesskit_action_requests(id, Action::SetValue) {
                if let Some(ActionData::NumericValue(set)) = request.data {
                    value = self.written(set);
                }
            }
            let steps = input.num_accesskit_action_requests(id, Action::Increment) as f64
                - input.num_accesskit_action_requests(id, Action::Decrement) as f64;
            if steps != 0.0 {
                let by = self.step.map_or_else(
                    || position_travel(POINTS_PER_CM, self.speed, 1.0),
                    |step| step.size.0,
                );
                value = self.written(value + steps * by);
            }
        });

        let drag_id = id.with("drag");
        if response.drag_started()
            && let Some(press) = ui.input(|input| input.pointer.press_origin())
        {
            let mapping = match self.speed {
                DragSpeed::Logarithmic { decades_per_cm } => Some(LogMapping::new(
                    near_zero(self.step.map(|step| step.size.0), &self.range),
                    decades_per_cm,
                )),
                DragSpeed::Linear { .. } => None,
            };
            let position = match mapping {
                Some(mapping) => mapping.position_of(value),
                None => value,
            };
            let drag = Drag {
                press,
                position,
                up: 0.0,
                mapping,
            };
            ui.data_mut(|data| data.insert_temp(drag_id, drag));
            pointer::hide(ui.ctx(), id, press);
        }
        if response.dragged()
            && let Some(mut drag) = ui.data(|data| data.get_temp::<Drag>(drag_id))
        {
            let travel = pointer::travel(ui);
            drag.up -= f64::from(travel.y);
            let multiplier = speed_multiplier(drag.up);
            drag.position += position_travel(f64::from(travel.x), self.speed, multiplier);
            drag.position = match drag.mapping {
                // Bounded in its own space, so a drag far past a bound
                // turns back at once.
                Some(mapping) => match &self.domain {
                    Some(domain) if !domain.is_periodic() => {
                        let at = |bound: slots::Bound| bound.value().map(|end| mapping.position_of(end));
                        drag.position
                            .max(at(domain.min()).unwrap_or(f64::NEG_INFINITY))
                            .min(at(domain.max()).unwrap_or(f64::INFINITY))
                    }
                    Some(_) | None => drag.position,
                },
                None => self.fitted(drag.position),
            };
            value = self.written(match drag.mapping {
                Some(mapping) => mapping.value_at(drag.position),
                None => drag.position,
            });
            ui.data_mut(|data| data.insert_temp(drag_id, drag));
            let scale = match drag.mapping {
                Some(mapping) => RulerScale::Logarithmic {
                    position: drag.position,
                    decades_per_point: position_travel(1.0, self.speed, multiplier),
                    mapping,
                },
                None => RulerScale::Linear {
                    value: drag.position,
                    value_per_point: position_travel(1.0, self.speed, multiplier),
                },
            };
            ruler::show(ui.ctx(), id, drag.press, &scale, multiplier);
        }
        if response.drag_stopped() {
            ui.data_mut(|data| data.remove::<Drag>(drag_id));
            pointer::restore(ui.ctx());
        }

        if (response.clicked() || response.double_clicked()) && !response.dragged() {
            let typing = Typing {
                text: format!("{value}"),
                ..Typing::default()
            };
            ui.data_mut(|data| data.insert_temp(typing_id, typing));
            ui.ctx().request_repaint();
        }

        if value != before {
            *self.value = T::from_f64(value);
            response.mark_changed();
        }
        response = response.on_hover_cursor(CursorIcon::ResizeHorizontal);
        self.paint(ui, &response, value);
        response.widget_info(|| WidgetInfo::drag_value(ui.is_enabled(), value));
        ui.ctx().accesskit_node_builder(response.id, |builder| {
            use egui::accesskit::Action;
            builder.add_action(Action::SetValue);
            builder.add_action(Action::Increment);
            builder.add_action(Action::Decrement);
            builder.clear_label();
            builder.set_value(self.formatted(value));
        });
        response
    }
}

impl<T: Numeric> NumberWidget<'_, T> {
    fn paint(&self, ui: &Ui, response: &Response, value: f64) {
        let visuals = ui.style().interact(response);
        let rect = response.rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, visuals.corner_radius, visuals.bg_fill);
        if let Some(range) = self.range.finite() {
            let periodic = self.domain.is_some_and(|domain| domain.is_periodic());
            let logarithmic = self.is_logarithmic();
            let anchor = fill_anchor(self.identity, range, logarithmic, periodic);
            if let Some(fill) = fill(value, anchor, range, logarithmic) {
                let (from, to) = (fill.from.min(fill.to), fill.from.max(fill.to));
                let fill_rect = egui::Rect::from_x_y_ranges(
                    rect.left() + rect.width() * from as f32..=rect.left() + rect.width() * to as f32,
                    rect.y_range(),
                );
                let color = if fill.past_the_range {
                    ui.visuals().warn_fg_color.gamma_multiply(0.35)
                } else {
                    ui.visuals().selection.bg_fill.gamma_multiply(0.6)
                };
                painter.rect_filled(fill_rect, visuals.corner_radius, color);
            }
        }
        let outside_the_domain = self.fitted(value) != value;
        let stroke = if outside_the_domain {
            Stroke::new(1.5, ui.visuals().warn_fg_color)
        } else {
            visuals.bg_stroke
        };
        painter.rect_stroke(rect, visuals.corner_radius, stroke, egui::StrokeKind::Inside);
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            self.formatted(value),
            egui::TextStyle::Button.resolve(ui.style()),
            visuals.text_color(),
        );
    }

    /// The field being typed into: Enter or leaving it commits, Escape
    /// cancels; an expression that does not evaluate keeps it open on Enter,
    /// framed in the error colour, and is dropped on leaving.
    fn typing(self, ui: &mut Ui, id: Id, rect: egui::Rect, mut typing: Typing) -> Response {
        let typing_id = id.with("typing");
        let edit_id = id.with("edit");
        let frame_color = typing
            .refused
            .as_ref()
            .map_or(Color32::TRANSPARENT, |_| ui.visuals().error_fg_color);
        let mut response = ui.put(
            rect,
            TextEdit::singleline(&mut typing.text)
                .id(edit_id)
                .horizontal_align(egui::Align::Center)
                .background_color(ui.visuals().extreme_bg_color),
        );
        if frame_color != Color32::TRANSPARENT {
            ui.painter()
                .rect_stroke(rect, 2.0, Stroke::new(1.5, frame_color), egui::StrokeKind::Outside);
        }
        if let Some(reason) = &typing.refused {
            response = response.on_hover_text(reason);
        }
        if !typing.focused_once {
            response.request_focus();
            typing.focused_once = true;
        }
        let (escaped, entered) = ui.input(|input| {
            (
                input.key_pressed(Key::Escape),
                input.events.iter().any(|event| {
                    matches!(event, Event::Key { key: Key::Enter, pressed: true, .. })
                }),
            )
        });
        if !response.lost_focus() {
            ui.data_mut(|data| data.insert_temp(typing_id, typing));
            return response;
        }
        if escaped {
            ui.data_mut(|data| data.remove::<Typing>(typing_id));
            return response;
        }
        match evaluated(&typing.text) {
            Ok(typed) => {
                ui.data_mut(|data| data.remove::<Typing>(typing_id));
                let typed = self.fitted(typed);
                let typed = if T::INTEGRAL { typed.round() } else { typed };
                if typed != self.value.to_f64() {
                    *self.value = T::from_f64(typed);
                    response.mark_changed();
                }
            }
            Err(reason) if entered => {
                typing.refused = Some(reason);
                typing.focused_once = false;
                ui.data_mut(|data| data.insert_temp(typing_id, typing));
            }
            Err(_) => {
                ui.data_mut(|data| data.remove::<Typing>(typing_id));
            }
        }
        response
    }
}

/// `text` as a math expression (`1e3`, `46/3`, `pi*2`, `sqrt(2)`): the
/// syntax of the Math expression node, read by the same evaluator.
fn evaluated(text: &str) -> Result<f64, String> {
    let value = meval::eval_str(text.trim()).map_err(|error| error.to_string())?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("{text} is not a finite number"))
    }
}

#[cfg(test)]
mod tests {
    use super::evaluated;

    #[test]
    fn a_typed_expression_is_evaluated() {
        assert_eq!(evaluated("1e3"), Ok(1000.0));
        assert!((evaluated("46/3").unwrap() - 46.0 / 3.0).abs() < 1e-12);
        assert!((evaluated(" pi*2 ").unwrap() - std::f64::consts::TAU).abs() < 1e-12);
        assert!(evaluated("1/0").is_err());
        assert!(evaluated("two").is_err());
    }
}
