use super::{aces_fitted, widened};
use crate::prelude::*;
use slots::prelude::*;
use slots::{
    AngleUnit, ColorToNumber, PlainType, RadianceToColor, ReadIn, ReadOut, Rounding, ValueType,
    bool_as_number, number_as_bool, oklab_from_linear_srgb, size_in_pixels,
};
use utils::Clamped;
use utils::ImageSize;

/// `value` read as `through` as `read_out` says: `None` for a value of another ValueType than the
/// reading's.
pub(super) fn read_out(
    value: &Value,
    read_out: ReadOut,
    through: PlainType,
) -> Result<Option<Value>> {
    let plain = through.value_type();
    let number = |number: f64| Some(Value::Number(NumberValue(number)));
    Ok(match read_out {
        ReadOut::AsIs if value.value_type().is_subtype_of(&plain) => widened(value.clone(), plain),
        ReadOut::AsIs => components_of(value)?
            .and_then(|components| Value::with_float_components(plain, &components)),
        ReadOut::InTimeUnit(unit) => match value {
            Value::Duration(duration) => {
                number(duration.in_seconds_f64() / unit.seconds_per_unit())
            }
            Value::TimePoint(time) => number(time.in_seconds_f64() / unit.seconds_per_unit()),
            _ => None,
        },
        ReadOut::InFrequencyUnit(unit) => match value {
            Value::Frequency(FrequencyValue(hertz)) => number(hertz / unit.hertz_per_unit()),
            _ => None,
        },
        ReadOut::InAngleUnit(unit) => match value {
            Value::Angle(AngleValue(radians)) => {
                number(AngleUnit::Radians.converted(*radians, unit))
            }
            _ => None,
        },
        ReadOut::OfRange(_) => {
            let remap = read_out.remap_of(value.value_type())?;
            value.scalar().and_then(|fraction| {
                number(remap.map_or(fraction, |remap| remap.applied(fraction)))
            })
        }
        ReadOut::ColorAsNumber(reading) => {
            let [r, g, b, _] = linear_channels(value)?;
            number(f64::from(match reading {
                ColorToNumber::Lightness => oklab_from_linear_srgb([r, g, b])[0],
                ColorToNumber::Average => (r + g + b) / 3.,
            }))
        }
        ReadOut::Channels(space) => {
            // A colour in the space it is held in, as it is: through linear light, it would
            // come back rounded.
            let [x, y, z, a] = match (value, space) {
                (Value::Color(color), ColorSpaceId::Srgb) => color.channels(),
                (Value::Radiance(light), ColorSpaceId::LinearSrgb) => light.channels(),
                _ => {
                    let [r, g, b, a] = linear_channels(value)?;
                    let [x, y, z] = space.from_linear_srgb([r, g, b]);
                    [x, y, z, a]
                }
            };
            let channels = [x, y, z, a].map(f64::from);
            // Into three numbers, the alpha left out.
            component_count(plain)
                .and_then(|count| channels.get(..count))
                .and_then(|channels| Value::with_float_components(plain, channels))
        }
    })
}

/// `plain`, a value of a plain type, read as a `to` as `read_in` says: `None` for a value the
/// reading makes nothing of.
pub(super) fn read_in(plain: &Value, read_in: ReadIn, to: ValueType) -> Result<Option<Value>> {
    let Some(components) = plain.float_components() else {
        return Err(internal_error!(
            "a route through a {:?} value, which is no plain type",
            DataType::of_value(plain)
        ));
    };
    let number = plain.scalar();
    Ok(match read_in {
        ReadIn::AsIs if plain.value_type().is_subtype_of(&to) => widened(plain.clone(), to),
        ReadIn::AsIs => Value::with_float_components(to, components),
        ReadIn::InTimeUnit(unit) => number.and_then(|number| {
            let seconds = number * unit.seconds_per_unit();
            match to {
                ValueType::Duration => {
                    Some(Value::Duration(DurationValue::from_seconds_f64(seconds)))
                }
                ValueType::TimePoint => {
                    Some(Value::TimePoint(TimePointValue::from_seconds_f64(seconds)))
                }
                _ => None,
            }
        }),
        ReadIn::InFrequencyUnit(unit) => {
            number.map(|number| Value::Frequency(FrequencyValue(number * unit.hertz_per_unit())))
        }
        ReadIn::InAngleUnit(unit) => number
            .map(|number| Value::Angle(AngleValue(unit.converted(number, AngleUnit::Radians)))),
        ReadIn::Rounded(rounding) => rounded_into(components, rounding, to)?,
        // Whole already: any rounding keeps them.
        ReadIn::Whole => rounded_into(components, Rounding::Round, to)?,
        ReadIn::AboveThreshold(threshold) => {
            number.map(|number| Value::Bool(BoolValue(number_as_bool(number, threshold))))
        }
        ReadIn::Normalized => {
            let length = components
                .iter()
                .map(|component| component * component)
                .sum::<f64>()
                .sqrt();
            // A vector of no length points nowhere: it stays 0, as `normalize_or_zero` does.
            let normalized: Vec<f64> = (components.iter())
                .map(|component| if length > 0. { component / length } else { 0. })
                .collect();
            Value::with_float_components(to, &normalized)
        }
        ReadIn::Channels(space) => {
            let channel = |index: usize| components.get(index).map(|component| *component as f32);
            let (Some(x), Some(y), Some(z)) = (channel(0), channel(1), channel(2)) else {
                return Ok(None);
            };
            let alpha = channel(3).unwrap_or(1.);
            let [r, g, b] = space.to_linear_srgb([x, y, z]);
            match to {
                ValueType::Radiance => Some(Value::Radiance(RadianceValue::new(r, g, b, alpha))),
                ValueType::Color => {
                    let [r, g, b] = [r, g, b].map(srgb_channel_from_linear);
                    Some(Value::Color(ColorValue::new(r, g, b, alpha)))
                }
                _ => None,
            }
        }
        ReadIn::ShownAsColor(reading) => match components {
            [r, g, b, a] => {
                let linear = [*r, *g, *b].map(|channel| channel as f32);
                let shown = match reading {
                    RadianceToColor::Tonemap => aces_fitted(linear),
                    RadianceToColor::Clamp => linear.map(|channel| channel.clamped(0., 1.)),
                };
                let [r, g, b] = shown.map(srgb_channel_from_linear);
                Some(Value::Color(ColorValue::new(r, g, b, *a as f32)))
            }
            _ => None,
        },
    })
}

/// How many numbers a value of `value_type` is, as a `usize`.
fn component_count(value_type: ValueType) -> Option<usize> {
    value_type.component_count().map(usize::from)
}

/// The numbers `value` is made of, read as floats: a vector's components, an integer's, a bool's
/// 0 or 1, a colour's linear channels and alpha. `None` for a value made of no numbers.
fn components_of(value: &Value) -> Result<Option<Vec<f64>>> {
    if let Some(numbers) = value.numeric_components() {
        return Ok(Some(numbers));
    }
    Ok(match value {
        Value::Bool(BoolValue(value)) => Some(vec![bool_as_number(*value)]),
        Value::ImageSize(ImageSizeValue(size)) => Some(size_in_pixels(*size).to_array().to_vec()),
        Value::Color(_) | Value::Radiance(_) => {
            Some(linear_channels(value)?.map(f64::from).to_vec())
        }
        _ => None,
    })
}

/// The linear red, green, blue and alpha of a colour, a `Color` widened to `Radiance`.
fn linear_channels(value: &Value) -> Result<[f32; 4]> {
    match widened_to(value, ValueType::Radiance)? {
        Value::Radiance(light) => Ok([light.r, light.g, light.b, light.a]),
        _ => Err(internal_error!("only a colour has channels")),
    }
}

/// `components` rounded into a `to` of integers: an `Integer`, an integer vector, or an
/// `ImageSize`, each axis then at least 1, as every consumer of an image size allocates.
fn rounded_into(components: &[f64], rounding: Rounding, to: ValueType) -> Result<Option<Value>> {
    if to == ValueType::ImageSize {
        let [width, height] = components else {
            return Ok(None);
        };
        let axis = |length: f64| -> Result<u32> {
            if length.is_nan() {
                return Err(
                    user_error!("an image size of NaN is no size").fix("give the size a number")
                );
            }
            Ok(rounding.applied(length).clamped(1., f64::from(u32::MAX)) as u32)
        };
        return Ok(Some(Value::ImageSize(ImageSizeValue(ImageSize::new(
            axis(*width)?,
            axis(*height)?,
        )?))));
    }
    let Some(mut value) = Value::default_of_value_type(to) else {
        return Ok(None);
    };
    let Some(own) = value.integer_components_mut() else {
        return Ok(None);
    };
    let Some(components) = components.get(..own.len()) else {
        return Ok(None);
    };
    for (integer, component) in own.iter_mut().zip(components) {
        // A float cast saturates at the integer bounds, and NaN becomes 0.
        *integer = rounding.applied(*component) as i64;
    }
    Ok(Some(value))
}

fn widened_to(value: &Value, value_type: ValueType) -> Result<Value> {
    widened(value.clone(), value_type).with_internal_context(|| {
        format!(
            "a {:?} value is no subtype of {value_type:?}",
            DataType::of_value(value)
        )
    })
}
