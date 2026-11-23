use egui::{Pos2, Rect, pos2};

/// The outline a node is drawn with, which its content picks per node
/// (`NodeContent::shape`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeShape {
    /// A body under a header, its pins down its sides.
    #[default]
    HeaderBox,
    /// A pill holding only the header's content, on the header's colour, its
    /// pins at the middle of its ends.
    Pill,
    /// A pill pointed at one end, where its pin is: an input of the graph
    /// points its output out to the right, an output its input in from the
    /// left.
    PointedPill { tip: Tip },
}

/// Which end of a pointed pill is pointed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tip {
    Left,
    Right,
}

/// The points of a round end's half circle.
const ROUND_END_SEGMENTS: usize = 12;

impl NodeShape {
    /// Whether `point` is inside a node of this shape filling `rect`.
    pub fn contains(self, rect: Rect, point: Pos2) -> bool {
        if !rect.contains(point) {
            return false;
        }
        let ends = match self {
            NodeShape::HeaderBox => return true,
            NodeShape::Pill => [End::Round, End::Round],
            NodeShape::PointedPill { tip: Tip::Left } => [End::Pointed, End::Round],
            NodeShape::PointedPill { tip: Tip::Right } => [End::Round, End::Pointed],
        };
        let radius = rect.height() / 2.0;
        let center_y = rect.center().y;
        let inside_end = |end: End, x_from_tip: f32, end_center: Pos2| match end {
            End::Round => point.distance(end_center) <= radius,
            End::Pointed => (point.y - center_y).abs() <= x_from_tip,
        };
        if point.x < rect.left() + radius {
            inside_end(
                ends[0],
                point.x - rect.left(),
                pos2(rect.left() + radius, center_y),
            )
        } else if point.x > rect.right() - radius {
            inside_end(
                ends[1],
                rect.right() - point.x,
                pos2(rect.right() - radius, center_y),
            )
        } else {
            true
        }
    }

    /// The closed outline of a pill filling `rect`, clockwise from its top
    /// left; `None` for a header box, which is a rounded rect.
    pub(super) fn outline(self, rect: Rect) -> Option<Vec<Pos2>> {
        let (left, right) = match self {
            NodeShape::HeaderBox => return None,
            NodeShape::Pill => (End::Round, End::Round),
            NodeShape::PointedPill { tip: Tip::Left } => (End::Pointed, End::Round),
            NodeShape::PointedPill { tip: Tip::Right } => (End::Round, End::Pointed),
        };
        let radius = rect.height() / 2.0;
        let center_y = rect.center().y;
        let (inner_left, inner_right) = (rect.left() + radius, rect.right() - radius);
        let mut points = Vec::with_capacity(2 * ROUND_END_SEGMENTS + 2);
        // The right end, from the top down.
        match right {
            End::Pointed => points.extend([
                pos2(inner_right, rect.top()),
                pos2(rect.right(), center_y),
                pos2(inner_right, rect.bottom()),
            ]),
            End::Round => points.extend(half_circle(
                pos2(inner_right, center_y),
                radius,
                -std::f32::consts::FRAC_PI_2,
            )),
        }
        // The left end, from the bottom up.
        match left {
            End::Pointed => points.extend([
                pos2(inner_left, rect.bottom()),
                pos2(rect.left(), center_y),
                pos2(inner_left, rect.top()),
            ]),
            End::Round => points.extend(half_circle(
                pos2(inner_left, center_y),
                radius,
                std::f32::consts::FRAC_PI_2,
            )),
        }
        Some(points)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Round,
    Pointed,
}

/// A half circle around `center`, starting at the angle `from` (radians,
/// y down) and turning clockwise.
fn half_circle(center: Pos2, radius: f32, from: f32) -> impl Iterator<Item = Pos2> {
    (0..=ROUND_END_SEGMENTS).map(move |step| {
        let angle = from + std::f32::consts::PI * step as f32 / ROUND_END_SEGMENTS as f32;
        center + radius * egui::vec2(angle.cos(), angle.sin())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pill_rect() -> Rect {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 20.0))
    }

    /// A pointed pill's corner past its tip is outside it, its tip inside.
    #[test]
    fn a_pointed_pill_holds_its_tip_and_not_the_corner_beside_it() {
        let right = NodeShape::PointedPill { tip: Tip::Right };
        assert!(right.contains(pill_rect(), pos2(99.0, 10.0)));
        assert!(!right.contains(pill_rect(), pos2(99.0, 1.0)));
        assert!(right.contains(pill_rect(), pos2(50.0, 1.0)));
        // The round end leaves its corners out too.
        assert!(!right.contains(pill_rect(), pos2(1.0, 1.0)));
        let left = NodeShape::PointedPill { tip: Tip::Left };
        assert!(left.contains(pill_rect(), pos2(1.0, 10.0)));
        assert!(!left.contains(pill_rect(), pos2(1.0, 19.0)));
    }

    #[test]
    fn a_header_box_holds_its_whole_rect() {
        assert!(NodeShape::HeaderBox.contains(pill_rect(), pos2(0.5, 0.5)));
    }

    /// The outline passes through the tip and stays within the rect.
    #[test]
    fn a_pointed_pill_s_outline_reaches_its_tip() {
        let outline = (NodeShape::PointedPill { tip: Tip::Right })
            .outline(pill_rect())
            .unwrap();
        assert!(outline.contains(&pos2(100.0, 10.0)));
        assert!(
            outline
                .iter()
                .all(|point| pill_rect().expand(0.01).contains(*point))
        );
    }
}
