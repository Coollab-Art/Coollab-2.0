use super::{AngleUnit, ColorSpace, Encoding};
use crate::ValueType;

/// One coordinate of a value described axis by axis (`Encoding::axes`): how it varies, and the
/// axis that makes it meaningless while about 0.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Axis {
    pub kind: AxisKind,
    /// The index of the axis this one means nothing on while that axis is about 0: OkLCh's hue
    /// when its chroma is. What CSS Color 4 calls a "powerless" component: a mix takes the other
    /// side's value for it.
    pub undefined_when: Option<usize>,
}

/// How an axis varies.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AxisKind {
    /// Along a line: mixed straight from one value to the other, and scaled by a premultiplied
    /// alpha.
    Linear,
    /// Around a circle of this period: mixed the short way round, and never scaled by an alpha,
    /// as scaling a coordinate of a circle means nothing.
    Periodic { period: f64 },
}

impl Axis {
    pub const LINEAR: Axis = Axis {
        kind: AxisKind::Linear,
        undefined_when: None,
    };

    pub const fn periodic(period: f64) -> Axis {
        Axis {
            kind: AxisKind::Periodic { period },
            undefined_when: None,
        }
    }

    pub fn is_periodic(&self) -> bool {
        match self.kind {
            AxisKind::Linear => false,
            AxisKind::Periodic { .. } => true,
        }
    }
}

impl AngleUnit {
    /// A full turn, in this unit.
    pub fn turn(self) -> f64 {
        self.per_turn()
    }
}

impl ColorSpace {
    /// Its three axes, alpha aside.
    pub fn axes(self) -> [Axis; 3] {
        match self {
            ColorSpace::LinearSrgb { .. } | ColorSpace::Srgb { .. } | ColorSpace::Oklab => {
                [Axis::LINEAR; 3]
            }
            ColorSpace::OkLCh => [
                Axis::LINEAR,
                Axis::LINEAR,
                Axis {
                    undefined_when: Some(1),
                    ..Axis::periodic(360.)
                },
            ],
        }
    }
}

impl Encoding {
    /// Its axes, one per component, for an encoding described axis by axis - a colour's alpha
    /// aside, which premultiplies its linear axes. `None` for what is not axis-wise: a direction
    /// and a 3D rotation, which move along a circle or a sphere as a whole, and what never mixes
    /// (`ValueType::is_interpolable`).
    pub fn axes(&self) -> Option<Vec<Axis>> {
        let linear = |count: usize| Some(vec![Axis::LINEAR; count]);
        match self {
            Encoding::Color { space, .. } => Some(space.axes().to_vec()),
            Encoding::Radiance { .. } => linear(3),
            Encoding::Angle { unit } | Encoding::Rotation2D { unit } => {
                Some(vec![Axis::periodic(unit.turn())])
            }
            Encoding::Direction2D | Encoding::Direction3D { .. } | Encoding::Rotation3D => None,
            encoding if encoding.value_type().is_interpolable() => {
                let count = encoding.value_type().component_count()?;
                linear(usize::from(count))
            }
            _ => None,
        }
    }
}

impl ValueType {
    /// Whether two values of it mix along their axes (`Encoding::axes`), rather than along a
    /// circle or a sphere as a whole (a direction, a 3D rotation).
    pub fn mixes_by_axes(self) -> bool {
        !matches!(
            self,
            ValueType::Direction2D | ValueType::Direction3D | ValueType::Rotation3D
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AlphaEncoding;

    /// OkLCh's hue is periodic, 360 degrees, and means nothing where its chroma is 0.
    #[test]
    fn oklch_s_hue_is_periodic_and_undefined_at_zero_chroma() {
        let axes = Encoding::color(ColorSpace::OkLCh, AlphaEncoding::Premultiplied)
            .axes()
            .unwrap();
        assert_eq!(axes.len(), 3);
        assert!(!axes[0].is_periodic() && !axes[1].is_periodic());
        assert_eq!(axes[2].kind, AxisKind::Periodic { period: 360. });
        assert_eq!(axes[2].undefined_when, Some(1));
    }

    /// An angle goes round once per turn of its unit.
    #[test]
    fn an_angle_s_period_is_a_turn_of_its_unit() {
        let period = |unit| match (Encoding::Angle { unit }).axes().unwrap()[0].kind {
            AxisKind::Periodic { period } => period,
            AxisKind::Linear => f64::NAN,
        };
        assert_eq!(period(AngleUnit::Degrees), 360.);
        assert_eq!(period(AngleUnit::Turns), 1.);
        assert!((period(AngleUnit::Radians) - std::f64::consts::TAU).abs() < 1e-12);
    }

    #[test]
    fn a_direction_is_not_described_axis_by_axis() {
        assert!(Encoding::Direction2D.axes().is_none());
        assert_eq!(Encoding::Position2D.axes().unwrap().len(), 2);
    }
}
