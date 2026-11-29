//! A value from one encoding of its ValueType into another, on the CPU and in a
//! shader: the one conversion a uniform write, a buffer's elements, a
//! particle kernel and a cleared attachment share, so a value and an image
//! read alike. See `254-Encodings as Contracts.md`.

use crate::gpu::texel_conversion::TexelConversion;
use slots::{AngleUnit, ColorLosses, Encoding};
use utils::{Result, internal_error, unsupported_error};

/// What turns a value of one encoding into one of another of its ValueType.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EncodingConversion {
    /// The same encoding: nothing to do.
    Unchanged,
    /// Only a width or a signedness changes: its components as they are,
    /// which their writer narrows.
    Components,
    /// A colour or `Radiance`, as a texel of an image is: its space, alpha,
    /// unit and range. What it loses of its alpha is composited over black,
    /// the default removal.
    Texel(TexelConversion),
    Angle {
        from: AngleUnit,
        to: AngleUnit,
    },
}

impl EncodingConversion {
    /// Errs between two ValueTypes - but a `Color` and `Radiance`, each shown as
    /// the other - and between two encodings no conversion joins.
    pub fn between(from: &Encoding, to: &Encoding) -> Result<Self> {
        if from == to {
            return Ok(EncodingConversion::Unchanged);
        }
        if from.value_type().is_color() && to.value_type().is_color() {
            return Ok(EncodingConversion::Texel(TexelConversion::between(
                from,
                to,
                ColorLosses::default(),
            )?));
        }
        if from.value_type() != to.value_type() {
            return Err(internal_error!(
                "a value of {from:?} converted into {to:?}, another kind"
            ));
        }
        Ok(match (from, to) {
            (
                Encoding::Angle { unit: from, .. } | Encoding::Rotation2D { unit: from, .. },
                Encoding::Angle { unit: to, .. } | Encoding::Rotation2D { unit: to, .. },
            ) => EncodingConversion::Angle {
                from: *from,
                to: *to,
            },
            _ if from.differs_only_in_storage(to) => EncodingConversion::Components,
            _ => {
                return Err(unsupported_error!(
                    "converting a value of {from:?} into {to:?}"
                ));
            }
        })
    }

    /// `components`, at most four floats of a value of its source, as the
    /// four of its target: a colour short of its alpha has one of 1, and
    /// what a target holds fewer of is left for its writer to drop.
    pub fn applied_to(&self, components: &[f64]) -> Result<[f64; 4]> {
        if components.len() > 4 {
            return Err(internal_error!(
                "a value of {} components converted as one of at most four",
                components.len()
            ));
        }
        let mut padded = [0., 0., 0., 1.];
        for (padded, component) in padded.iter_mut().zip(components) {
            *padded = *component;
        }
        Ok(match self {
            EncodingConversion::Unchanged | EncodingConversion::Components => padded,
            EncodingConversion::Texel(conversion) => conversion
                .applied_to(padded.map(|component| component as f32))?
                .map(f64::from),
            EncodingConversion::Angle { from, to } => {
                padded.map(|component| from.converted(component, *to))
            }
        })
    }

    /// [`Self::applied_to`] on the four channels of a colour.
    pub fn applied_to_channels(&self, channels: [f32; 4]) -> Result<[f32; 4]> {
        Ok(self
            .applied_to(&channels.map(f64::from))?
            .map(|channel| channel as f32))
    }

    /// The WGSL converting `expression`, a value of its source, into its
    /// target, calling the functions of `encoding_conversion_wgsl` its
    /// steps take. Errs on a change of width or signedness, which only the
    /// caller, knowing the shader types on both sides, can write.
    pub fn wgsl(&self, expression: &str) -> Result<String> {
        match self {
            EncodingConversion::Unchanged => Ok(expression.to_owned()),
            EncodingConversion::Components => Err(unsupported_error!(
                "changing a value's width or signedness in a shader"
            )),
            EncodingConversion::Texel(conversion) => conversion.wgsl_applied_to(expression),
            EncodingConversion::Angle { from, to } => Ok(if from == to {
                expression.to_owned()
            } else {
                format!("({expression} * {:?})", from.converted(1., *to) as f32)
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::FloatWidth;
    use slots::prelude::{ColorValue, RadianceValue};

    /// A colour is shown as `Radiance` and back, as an image's texels are:
    /// what a colour clearing a `Radiance` attachment takes.
    #[test]
    fn a_colour_and_radiance_convert_into_each_other() {
        let (color, light) = (ColorValue::ENCODING, RadianceValue::ENCODING);
        assert!(EncodingConversion::between(&color, &light).is_ok());
        assert!(EncodingConversion::between(&light, &color).is_ok());
    }

    #[test]
    fn two_other_kinds_never_convert() {
        let angle = Encoding::Angle {
            width: FloatWidth::F32,
            unit: AngleUnit::Radians,
        };
        assert!(EncodingConversion::between(&Encoding::Number(FloatWidth::F32), &angle).is_err());
    }
}
