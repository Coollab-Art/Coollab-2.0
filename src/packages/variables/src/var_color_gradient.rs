use crate::var_color::ColorData;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ColorStop {
    pub position: f32,
    pub color: ColorData,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ColorGradient {
    pub stops: Vec<ColorStop>, // Always sorted by stop.position
}

impl Default for ColorGradient {
    fn default() -> Self {
        ColorGradient {
            stops: vec![
                ColorStop {
                    position: 0.0,
                    color: ColorData {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                    },
                },
                ColorStop {
                    position: 1.0,
                    color: ColorData {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    },
                },
            ],
        }
    }
}

impl ColorGradient {
    pub fn sort_stops(&mut self) {
        self.stops.sort_by(|a, b| {
            a.position
                .partial_cmp(&b.position)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    /// Returns the interpolated color at the given position (0.0 to 1.0).
    /// - 0 stops: returns black
    /// - 1 stop: returns that stop's color
    /// - Otherwise: linear interpolation between surrounding stops
    pub fn interpolate_color_at(&self, position: f32) -> ColorData {
        let position = position.clamp(0.0, 1.0);

        if self.stops.is_empty() {
            return ColorData {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            };
        }
        if self.stops.len() == 1 {
            return self.stops[0].color;
        }

        // Before first stop
        if position <= self.stops[0].position {
            return self.stops[0].color;
        }
        // After last stop
        if position >= self.stops[self.stops.len() - 1].position {
            return self.stops[self.stops.len() - 1].color;
        }

        // Find the two surrounding stops
        for i in 0..self.stops.len() - 1 {
            let left = &self.stops[i];
            let right = &self.stops[i + 1];
            if position >= left.position && position <= right.position {
                let range = right.position - left.position;
                if range <= 0.0 {
                    return left.color;
                }
                let t = (position - left.position) / range;
                return lerp_color(left.color, right.color, t);
            }
        }

        // Fallback (shouldn't happen with sorted stops)
        self.stops[self.stops.len() - 1].color
    }

    /// Inserts a new stop at the given position with the interpolated color, then re-sorts.
    pub fn insert_stop(&mut self, position: f32) {
        let color = self.interpolate_color_at(position);
        self.stops.push(ColorStop { position, color });
        self.sort_stops();
    }

    /// Removes the stop at the given index.
    pub fn remove_stop(&mut self, index: usize) {
        if index < self.stops.len() {
            self.stops.remove(index);
        }
    }
}

fn lerp_color(a: ColorData, b: ColorData, t: f32) -> ColorData {
    ColorData {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    fn color(r: f32, g: f32, b: f32, a: f32) -> ColorData {
        ColorData { r, g, b, a }
    }

    #[test]
    fn empty_gradient_returns_opaque_black() {
        let gradient = ColorGradient { stops: vec![] };
        let c = gradient.interpolate_color_at(0.5);
        assert!(approx_eq(c.r, 0.0));
        assert!(approx_eq(c.g, 0.0));
        assert!(approx_eq(c.b, 0.0));
        assert!(approx_eq(c.a, 1.0));
    }

    #[test]
    fn single_stop_returns_that_color() {
        let gradient = ColorGradient {
            stops: vec![ColorStop {
                position: 0.5,
                color: color(0.25, 0.5, 0.75, 1.0),
            }],
        };
        let c = gradient.interpolate_color_at(0.0);
        assert!(approx_eq(c.r, 0.25));
        assert!(approx_eq(c.g, 0.5));
        assert!(approx_eq(c.b, 0.75));
    }

    #[test]
    fn interpolation_clamps_out_of_range_input() {
        let gradient = ColorGradient::default();
        let below = gradient.interpolate_color_at(-1.0);
        assert!(approx_eq(below.r, 0.0));
        let above = gradient.interpolate_color_at(2.0);
        assert!(approx_eq(above.r, 1.0));
    }

    #[test]
    fn duplicate_position_does_not_divide_by_zero() {
        let gradient = ColorGradient {
            stops: vec![
                ColorStop {
                    position: 0.5,
                    color: color(0.2, 0.0, 0.0, 1.0),
                },
                ColorStop {
                    position: 0.5,
                    color: color(0.8, 0.0, 0.0, 1.0),
                },
            ],
        };
        // At the shared position we pick the left stop, no NaN.
        let c = gradient.interpolate_color_at(0.5);
        assert!(c.r.is_finite());
    }

    #[test]
    fn insert_stop_keeps_sorted_and_uses_interpolated_color() {
        let mut gradient = ColorGradient::default();
        gradient.insert_stop(0.5);
        let positions: Vec<f32> = gradient.stops.iter().map(|s| s.position).collect();
        assert_eq!(positions, vec![0.0, 0.5, 1.0]);
        // Inserted color is the interpolated midpoint (0.5 gray).
        let mid = &gradient.stops[1].color;
        assert!(approx_eq(mid.r, 0.5));
    }

    #[test]
    fn remove_stop_out_of_bounds_is_noop() {
        // Guards against removing the explicit bounds check: without it
        // `Vec::remove(99)` would panic.
        let mut gradient = ColorGradient::default();
        gradient.remove_stop(99);
    }
}
