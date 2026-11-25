//! The ladder a drag shows beside the field: the speed multipliers a decade
//! apart, x0.01 at the bottom to x100 at the top, centred on where the
//! hidden cursor was pressed, and the current one sliding between them as
//! the drag goes up or down.

use super::math::SPEED_DECADES;
use egui::{Align2, Context, FontId, Id, LayerId, Order, Pos2, Rect, Shape, Stroke, pos2};

/// The height of a decade on the ladder, in points: its own scale, far
/// shorter than the vertical travel a decade takes.
const DECADE_IN_POINTS: f32 = 22.0;

/// Draws the ladder right of `field`, centred on `press`, its marker at
/// `multiplier`.
pub fn show(ctx: &Context, owner: Id, field: Rect, press: Pos2, multiplier: f64) {
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, owner.with("ladder")));
    let style = ctx.global_style();
    let visuals = &style.visuals;
    let decades = f64::from(SPEED_DECADES);
    let y_of = |decade: f64| press.y - decade as f32 * DECADE_IN_POINTS;
    // The current multiplier's label left of the rail, the decades' right.
    let rail_x = field.right() + 56.0;
    let frame = Rect::from_min_max(
        pos2(field.right() + 6.0, y_of(decades) - 10.0),
        pos2(rail_x + 46.0, y_of(-decades) + 10.0),
    );
    painter.rect(
        frame,
        4.0,
        visuals.window_fill,
        visuals.window_stroke,
        egui::StrokeKind::Inside,
    );
    let faint = visuals.weak_text_color();
    let rail = Stroke::new(1.0, faint);
    painter.line_segment(
        [pos2(rail_x, y_of(decades)), pos2(rail_x, y_of(-decades))],
        rail,
    );
    for decade in -SPEED_DECADES..=SPEED_DECADES {
        let y = y_of(f64::from(decade));
        painter.line_segment([pos2(rail_x - 3.0, y), pos2(rail_x + 3.0, y)], rail);
        let label = format!("x{}", 10f64.powi(decade));
        painter.text(
            pos2(rail_x + 7.0, y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(10.0),
            faint,
        );
    }
    let marker_y = y_of(multiplier.log10());
    painter.add(Shape::convex_polygon(
        vec![
            pos2(rail_x - 1.0, marker_y),
            pos2(rail_x - 7.0, marker_y - 4.0),
            pos2(rail_x - 7.0, marker_y + 4.0),
        ],
        visuals.selection.bg_fill,
        Stroke::NONE,
    ));
    painter.text(
        pos2(rail_x - 10.0, marker_y),
        Align2::RIGHT_CENTER,
        format!("x{}", with_two_significant_digits(multiplier)),
        FontId::proportional(12.0),
        visuals.text_color(),
    );
}

/// Two significant digits.
fn with_two_significant_digits(multiplier: f64) -> String {
    let digits = (1 - multiplier.abs().log10().floor() as i32).max(0) as usize;
    format!("{multiplier:.digits$}")
}
