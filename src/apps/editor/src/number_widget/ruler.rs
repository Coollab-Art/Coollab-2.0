//! The ruler a drag shows above the field, where the hidden cursor was
//! pressed: round values' ticks, centred on the value and scrolling with it,
//! their spacing zooming with the speed, which the label beside it reads.

use super::math::{LogMapping, decimals_for, tick_spacing};
use egui::{Align2, Context, FontId, Id, LayerId, Order, Pos2, Rect, Shape, Stroke, pos2, vec2};

const HALF_WIDTH: f32 = 160.0;
const MIN_TICK_SPACING_IN_POINTS: f64 = 60.0;

/// What the ruler shows: the drag's scale, at its position.
pub enum RulerScale {
    /// `value_per_point` the value a point of travel moves.
    Linear { value: f64, value_per_point: f64 },
    /// `decades_per_point` the position a point of travel moves.
    Logarithmic {
        position: f64,
        decades_per_point: f64,
        mapping: LogMapping,
    },
}

/// Draws the ruler above `press`, the multiplier `x{multiplier}` beside it.
pub fn show(ctx: &Context, owner: Id, press: Pos2, scale: &RulerScale, multiplier: f64) {
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, owner.with("ruler")));
    let visuals = ctx.global_style().visuals.clone();
    let center = press + vec2(0.0, -34.0);
    let frame = Rect::from_center_size(center, vec2(2.0 * HALF_WIDTH + 70.0, 34.0))
        .translate(vec2(35.0, 0.0));
    painter.rect(
        frame,
        4.0,
        visuals.window_fill,
        visuals.window_stroke,
        egui::StrokeKind::Inside,
    );
    let ink = visuals.text_color();
    let faint = visuals.weak_text_color();
    let font = FontId::proportional(10.0);
    let baseline = center.y + 6.0;
    painter.line_segment(
        [pos2(center.x - HALF_WIDTH, baseline), pos2(center.x + HALF_WIDTH, baseline)],
        Stroke::new(1.0, faint),
    );
    let tick = |x: f32, label: Option<String>| {
        if (x - center.x).abs() > HALF_WIDTH {
            return;
        }
        let height = if label.is_some() { 6.0 } else { 3.0 };
        painter.line_segment(
            [pos2(x, baseline), pos2(x, baseline - height)],
            Stroke::new(1.0, ink),
        );
        if let Some(label) = label {
            painter.text(pos2(x, baseline - 7.0), Align2::CENTER_BOTTOM, label, font.clone(), ink);
        }
    };
    match *scale {
        RulerScale::Linear {
            value,
            value_per_point,
        } => {
            let spacing = tick_spacing(value_per_point, MIN_TICK_SPACING_IN_POINTS);
            let decimals = decimals_for(spacing);
            let span = f64::from(HALF_WIDTH) * value_per_point.abs();
            let first = ((value - span) / spacing).ceil() as i64;
            let last = ((value + span) / spacing).floor() as i64;
            for index in first..=last.min(first + 64) {
                let at = index as f64 * spacing;
                let x = center.x + ((at - value) / value_per_point) as f32;
                tick(x, Some(format!("{at:.decimals$}")));
            }
        }
        RulerScale::Logarithmic {
            position,
            decades_per_point,
            mapping,
        } => {
            let span = f64::from(HALF_WIDTH) * decades_per_point.abs();
            let near_zero_decade = mapping.near_zero.log10().floor() as i32;
            let mut last_label_x = f32::NEG_INFINITY;
            let mut ticks: Vec<f64> = vec![0.0];
            for decade in near_zero_decade..=near_zero_decade + 40 {
                for mantissa in [1.0, 2.0, 5.0] {
                    let magnitude = mantissa * 10f64.powi(decade);
                    if magnitude >= mapping.near_zero {
                        ticks.push(magnitude);
                        ticks.push(-magnitude);
                    }
                }
            }
            ticks.sort_by(f64::total_cmp);
            for value in ticks {
                let at = mapping.position_of(value);
                if (at - position).abs() > span {
                    continue;
                }
                let x = center.x + ((at - position) / decades_per_point) as f32;
                let labelled = x - last_label_x > 46.0;
                if labelled {
                    last_label_x = x;
                }
                tick(x, labelled.then(|| format!("{value}")));
            }
        }
    }
    // The value's mark, at the middle.
    painter.add(Shape::convex_polygon(
        vec![
            pos2(center.x, baseline + 1.0),
            pos2(center.x - 4.0, baseline + 7.0),
            pos2(center.x + 4.0, baseline + 7.0),
        ],
        visuals.selection.bg_fill,
        Stroke::NONE,
    ));
    painter.text(
        pos2(center.x + HALF_WIDTH + 8.0, center.y),
        Align2::LEFT_CENTER,
        format!("x{}", round_for_label(multiplier)),
        FontId::proportional(12.0),
        ink,
    );
}

/// Two significant digits.
fn round_for_label(multiplier: f64) -> String {
    let digits = (1 - multiplier.abs().log10().floor() as i32).max(0) as usize;
    format!("{multiplier:.digits$}")
}
