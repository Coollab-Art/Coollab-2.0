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
