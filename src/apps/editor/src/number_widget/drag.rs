use super::math::{LogMapping, speed_multiplier, travel_in_position};
use super::{Field, ladder, pointer};
use egui::emath::Numeric;
use egui::{Id, Pos2, Rect, Ui};
use utils::Clamped;

/// A drag in progress, in the widget's memory.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drag {
    pub(super) press: Pos2,
    pub(super) up_in_points: f64,
    pub(super) position: DragPosition,
    /// The lowest and highest value it reaches.
    pub(super) value_bounds: (f64, f64),
    /// The same, in the position's unit.
    pub(super) position_bounds: (f64, f64),
}

/// Where a drag holds the value, apart from snapping: what travel moves.
#[derive(Clone, Copy, Debug)]
pub(super) enum DragPosition {
    /// The value itself, unsnapped.
    Linear(f64),
    /// A position in decades, which `mapping` turns into a value.
    Logarithmic { position: f64, mapping: LogMapping },
}

impl<T: Numeric> Field<'_, '_, T> {
    pub(super) fn start_drag(&self, ui: &Ui, id: Id, press: Pos2, value: f64) {
        let position = match self.log_mapping {
            Some(mapping) => DragPosition::Logarithmic {
                position: mapping.position_of(value),
                mapping,
            },
            None => DragPosition::Linear(value),
        };
        let (low, high) = self.drag_bounds_in_values(value);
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
    pub(super) fn continue_drag(&self, ui: &Ui, id: Id, field: Rect, mut drag: Drag) -> f64 {
        let travel = pointer::travel(ui);
        drag.up_in_points -= f64::from(travel.y);
        let multiplier = speed_multiplier(drag.up_in_points);
        let moved = travel_in_position(f64::from(travel.x), self.widget.speed, multiplier);
        let (low, high) = drag.position_bounds;
        // The position itself is held at the bounds, so a drag far past one
        // turns back at once; a cycle's, unbounded, wraps instead.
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

    /// The lowest and highest values a drag from `start` reaches: the range
    /// it shows; unbounded for a cycle; and from a value past one end of the
    /// range - one typed there - unbounded on that side only, so the drag
    /// moves on from it rather than snapping back, and still stops at the
    /// other end.
    fn drag_bounds_in_values(&self, start: f64) -> (f64, f64) {
        if (self.widget.domain).is_some_and(|domain| domain.is_periodic()) {
            return (f64::NEG_INFINITY, f64::INFINITY);
        }
        let low = self.shown_range.min().unwrap_or(f64::NEG_INFINITY);
        let high = self.shown_range.max().unwrap_or(f64::INFINITY);
        (
            if start < low { f64::NEG_INFINITY } else { low },
            if start > high { f64::INFINITY } else { high },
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
}
