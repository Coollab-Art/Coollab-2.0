use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::*;
use slots::{
    AngleUnit, ColorToNumber, RadianceToColor, ReadIn, ReadOut, ResolvedConversion, Rounding,
    Route, SlotType, SubtypeReading, ValueType, ValueTypeStep, bool_as_number,
    linear_srgb_from_oklab, number_as_bool, oklab_from_linear_srgb, size_in_pixels,
};
use utils::Clamped;
use utils::ImageSize;

/// A value converted into a `to`: its alpha removed, its ValueType converted,
/// then fitted into a domain, each part present only where the conversion
/// needs it (`slots::ResolvedConversion`). Each part is matched exhaustively, so
/// a new conversion is a compile error until it is performed here. A subtype
/// or the ValueType a shader stores a value as (`ValueTypeStep::Subtype`,
/// `ShaderStorage`) converts the one way there is, `ImageSize` -> `Vector2`
/// so a float uniform can read an integer size. See
/// `97-ImageSize Value and Conversions.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvert {
    pub input: UntypedInputPin,
    pub to: DataType,
    pub conversion: ResolvedConversion,
}

impl Execute for OpConvert {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let value = ctx.resolve_value(self.input.from)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(
            self.converted(&value)?,
        )]))
    }
}

impl OpTraits for OpConvert {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        unsupported: || None,
    };
}

impl OpConvert {
    /// `value` as the op converts it. Errs on a result of another ValueType than
    /// `to`'s, which a step not converting into it would give.
    pub fn converted(&self, value: &Value) -> Result<Value> {
        let to_value_type = single_value_type_of(&self.to)?;
        let without_alpha = match self.conversion.alpha {
            Some(removal) => without_alpha(value, removal)?,
            None => value.clone(),
        };
        let value_conversion = self.conversion.value;
        let stepped = match &value_conversion.value_type_step {
            Some(step) => converted_by_step(&without_alpha, step, to_value_type)?,
            None => without_alpha,
        };
        let fitted = match value_conversion.fit {
            Some(fit) => stepped.fitted(fit).with_internal_context(|| {
                format!("a {:?} value has nothing to fit", stepped.value_type())
            }),
            None => Ok(stepped),
        }
        .and_then(|fitted| {
            let value_type = fitted.value_type();
            if value_type != to_value_type {
                return Err(internal_error!(
                    "the conversion gave a {value_type:?} value"
                ));
            }
            Ok(fitted)
        });
        fitted.with_internal_context(|| {
            format!(
                "converting a {:?} value to {:?}",
                DataType::of_value(value),
                self.to
            )
        })
    }
}

/// Whether the compiler converts a value of `from` to `to` by itself: a subtype
/// (`ValueTypeStep::implicit_between`), or into the ValueType a shader stores it as. Lets the compiler reject an impossible conversion at codegen time
/// rather than at frame time.
pub fn is_convertible(from: &DataType, to: &DataType) -> bool {
    let (Some(from), Some(to)) = (from.as_slot(), to.as_slot()) else {
        return false;
    };
    let (Some(from_value_type), Some(to_value_type)) =
        (from.single_value_type(), to.single_value_type())
    else {
        return false;
    };
    ValueTypeStep::implicit_between(from, to).is_some()
        || shader_storage(*from_value_type, *to_value_type).is_some()
}

/// Errs unless `step` converts a value of `from` into one of `to`: what
/// codegen checks of every value conversion, so a wrong one fails when
/// compiled rather than at frame time. No step converts between two values
/// of one ValueType only.
pub fn verify_value_type_step(
    from: &DataType,
    to: &DataType,
    step: Option<&ValueTypeStep>,
) -> Result<()> {
    let (from_value_type, to_value_type) = (single_value_type_of(from)?, single_value_type_of(to)?);
    let converts = match step {
        None => from_value_type == to_value_type,
        Some(ValueTypeStep::ShaderStorage) => {
            shader_storage(from_value_type, to_value_type).is_some()
        }
        Some(ValueTypeStep::EnumPosition(_)) => {
            from_value_type == ValueType::Enum && to_value_type == ValueType::Integer
        }
        Some(step) => [
            ValueTypeStep::between(&from_value_type, &to_value_type),
            ValueTypeStep::route_between(&from_value_type, &to_value_type),
        ]
        .into_iter()
        .flatten()
        .any(|between| between.is_same_step_as(step)),
    };
    if converts {
        Ok(())
    } else {
        Err(internal_error!(
            "no conversion {step:?} from {from:?} to {to:?}"
        ))
    }
}

fn single_value_type_of(data_type: &DataType) -> Result<ValueType> {
    data_type
        .as_slot()
        .and_then(SlotType::single_value_type)
        .copied()
        .with_internal_context(|| format!("converting a value of {data_type:?}, which is no value"))
}

fn without_alpha(value: &Value, removal: AlphaRemoval) -> Result<Value> {
    match value {
        Value::Color(color) => {
            let [r, g, b, a] = removal.removed_from(color.channels(), ColorSpaceId::Srgb);
            Ok(Value::Color(ColorValue::new(r, g, b, a)))
        }
        Value::Radiance(light) => {
            let [r, g, b, a] = removal.removed_from(light.channels(), ColorSpaceId::LinearSrgb);
            Ok(Value::Radiance(RadianceValue::new(r, g, b, a)))
        }
        other => Err(internal_error!(
            "a {:?} value has no alpha to remove",
            DataType::of_value(other)
        )),
    }
}

fn converted_by_step(
    value: &Value,
    step: &ValueTypeStep,
    to_value_type: ValueType,
) -> Result<Value> {
    let converted = match step {
        ValueTypeStep::Subtype => widened(value.clone(), to_value_type),
        ValueTypeStep::ShaderStorage => {
            shader_storage(value.value_type(), to_value_type).and_then(|convert| convert(value))
        }
        ValueTypeStep::EnumPosition(labels) => match value {
            Value::Enum(value) => Some(Value::Integer(IntegerValue(enum_position(value, labels)?))),
            _ => None,
        },
        ValueTypeStep::Route(route) => match read_out(value, route)? {
            Some(plain) => read_in(&plain, route.into, to_value_type)?,
            None => None,
        },
        ValueTypeStep::Drawn => {
            return Err(internal_error!(
                "a single signed distance drawn, which no pixel spreads (`slots::plug` refuses it)"
            ));
        }
    };
    converted.with_internal_context(|| {
        format!(
            "no {step:?} from a {:?} value to a {to_value_type:?}",
            DataType::of_value(value)
        )
    })
}

/// `value` read as the plain type of `route`'s family, as its `out` half says: `None` for a value
/// of another ValueType than the reading's.
fn read_out(value: &Value, route: &Route) -> Result<Option<Value>> {
    let plain = route.family.plain();
    let number = |number: f64| Some(Value::Number(NumberValue(number)));
    Ok(match route.out {
        ReadOut::AsIs if value.value_type().is_subtype_of(&plain) => widened(value.clone(), plain),
        ReadOut::AsIs => components_of(value).and_then(|components| with_components(plain, &components)),
        ReadOut::InTimeUnit(unit) => match value {
            Value::Duration(duration) => number(duration.in_seconds_f64() / unit.seconds_per_unit()),
            Value::TimePoint(time) => number(time.in_seconds_f64() / unit.seconds_per_unit()),
            _ => None,
        },
        ReadOut::InFrequencyUnit(unit) => match value {
            Value::Frequency(FrequencyValue(hertz)) => number(hertz / unit.hertz_per_unit()),
            _ => None,
        },
        ReadOut::InAngleUnit(unit) => match value {
            Value::Angle(AngleValue(radians)) => number(AngleUnit::Radians.converted(*radians, unit)),
            _ => None,
        },
        ReadOut::OfRange(_) => {
            let remap = route.out.remap_of(value.value_type())?;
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
            with_components(plain, &[x, y, z, a].map(f64::from))
        }
    })
}

/// `plain`, a value of a family's plain type, read as a `to` as `into` says: `None` for a value
/// the reading makes nothing of.
fn read_in(plain: &Value, into: ReadIn, to: ValueType) -> Result<Option<Value>> {
    let Some(components) = plain.float_components() else {
        return Err(internal_error!(
            "a route through a {:?} value, which is no plain type",
            DataType::of_value(plain)
        ));
    };
    let number = plain.scalar();
    Ok(match into {
        ReadIn::AsIs if plain.value_type().is_subtype_of(&to) => widened(plain.clone(), to),
        ReadIn::AsIs => with_components(to, components),
        ReadIn::InTimeUnit(unit) => number.and_then(|number| {
            let seconds = number * unit.seconds_per_unit();
            match to {
                ValueType::Duration => Some(Value::Duration(DurationValue::from_seconds_f64(seconds))),
                ValueType::TimePoint => {
                    Some(Value::TimePoint(TimePointValue::from_seconds_f64(seconds)))
                }
                _ => None,
            }
        }),
        ReadIn::InFrequencyUnit(unit) => {
            number.map(|number| Value::Frequency(FrequencyValue(number * unit.hertz_per_unit())))
        }
        ReadIn::InAngleUnit(unit) => {
            number.map(|number| Value::Angle(AngleValue(unit.converted(number, AngleUnit::Radians))))
        }
        ReadIn::Rounded(rounding) => rounded_into(components, rounding, to)?,
        ReadIn::AboveThreshold(threshold) => {
            number.map(|number| Value::Bool(BoolValue(number_as_bool(number, threshold))))
        }
        ReadIn::Normalized => {
            let length = components.iter().map(|component| component * component).sum::<f64>().sqrt();
            // A vector of no length points nowhere: it stays 0, as `normalize_or_zero` does.
            let normalized = components.iter().map(|component| {
                if length > 0. {
                    component / length
                } else {
                    0.
                }
            });
            with_components(to, &normalized.collect::<Vec<_>>())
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

/// The numbers `value` is made of, read as floats: a vector's components, an integer's, a bool's
/// 0 or 1, a colour's linear channels and alpha. `None` for a value made of no numbers.
fn components_of(value: &Value) -> Option<Vec<f64>> {
    if let Some(components) = value.float_components() {
        return Some(components.to_vec());
    }
    if let Some(integers) = value.integer_components() {
        return Some(integers.iter().map(|integer| *integer as f64).collect());
    }
    match value {
        Value::Bool(BoolValue(value)) => Some(vec![bool_as_number(*value)]),
        Value::ImageSize(ImageSizeValue(size)) => Some(size_in_pixels(*size).to_array().to_vec()),
        Value::Color(_) | Value::Radiance(_) => {
            linear_channels(value).ok().map(|channels| channels.map(f64::from).to_vec())
        }
        _ => None,
    }
}

/// The linear red, green, blue and alpha of a colour, a `Color` widened to `Radiance`.
fn linear_channels(value: &Value) -> Result<[f32; 4]> {
    match widened_to(value, ValueType::Radiance)? {
        Value::Radiance(light) => Ok([light.r, light.g, light.b, light.a]),
        _ => Err(internal_error!("only a colour has channels")),
    }
}

/// A value of `value_type`, made of floats alone, holding `components`, the first of them as many
/// as it holds: `None` for a ValueType made of other than floats, or of more than given.
fn with_components(value_type: ValueType, components: &[f64]) -> Option<Value> {
    let mut value = Value::default_of_value_type(value_type)?;
    let own = value.float_components_mut()?;
    own.copy_from_slice(components.get(..own.len())?);
    Some(value)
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
            Ok(rounded(length, rounding).clamped(1., f64::from(u32::MAX)) as u32)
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
        *integer = rounded(*component, rounding) as i64;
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

/// `value` converted to `value_type`, a supertype of its own, one subtype step at
/// a time.
fn widened(value: Value, value_type: ValueType) -> Option<Value> {
    let own = value.value_type();
    if own == value_type {
        return Some(value);
    }
    let step = own.subtype_step_towards(value_type)?;
    widened(subtype_step(&value, step)?, value_type)
}

/// `value` as a value of `supertype`, one of its ValueType's supertypes, read as `reading` says
/// (`ValueType::supertypes`, which a test keeps in step with it): `None` for any other.
fn subtype_step(value: &Value, (supertype, reading): (ValueType, SubtypeReading)) -> Option<Value> {
    let converted = match (reading, value, supertype) {
        // A level of Oklab lightness, as a pixel read as a grey is (`PixelValueTypeStep::Grey`),
        // encoded as a colour value holds it.
        (SubtypeReading::Grey, Value::Percentage(PercentageValue(level)), ValueType::Color)
        | (SubtypeReading::Grey, Value::Number(NumberValue(level)), ValueType::Color) => {
            let [r, g, b] =
                linear_srgb_from_oklab([*level as f32, 0., 0.]).map(srgb_channel_from_linear);
            Value::Color(ColorValue::new(r, g, b, 1.))
        }
        // Straight, as a colour value holds it: the encoding conversion premultiplies it for a
        // consumer that wants it so.
        (SubtypeReading::WhiteAtAlpha, Value::Opacity(OpacityValue(opacity)), ValueType::Color) => {
            Value::Color(ColorValue::new(1., 1., 1., *opacity as f32))
        }
        (SubtypeReading::Grey | SubtypeReading::WhiteAtAlpha, _, _) => return None,
        (SubtypeReading::Kept, value, supertype) => kept_as_supertype(value, supertype)?,
    };
    Some(converted)
}

/// `value` as the same value of `supertype`, one of its ValueType's supertypes it reads as
/// [`SubtypeReading::Kept`]: `None` for any other.
fn kept_as_supertype(value: &Value, supertype: ValueType) -> Option<Value> {
    let converted = match (value, supertype) {
        (Value::Integer(IntegerValue(integer)), ValueType::Number) => {
            Value::Number(NumberValue(*integer as f64))
        }
        (Value::Bool(BoolValue(value)), ValueType::Number) => {
            Value::Number(NumberValue(bool_as_number(*value)))
        }
        (Value::Opacity(OpacityValue(opacity)), ValueType::Number) => {
            Value::Number(NumberValue(*opacity))
        }
        // The light it shows, 1 being the reference white.
        (Value::Color(color), ValueType::Radiance) => {
            let [r, g, b] = [color.r, color.g, color.b].map(srgb_channel_to_linear);
            Value::Radiance(RadianceValue::new(r, g, b, color.a))
        }
        (Value::Text(TextValue(text)), ValueType::RichText) => Value::RichText(RichTextValue(
            text.chars()
                .map(|character| RichChar {
                    character,
                    ..RichChar::default()
                })
                .collect(),
        )),
        (Value::ImageSize(ImageSizeValue(size)), ValueType::Size2D) => {
            Value::Size2D(Size2DValue(size_in_pixels(*size)))
        }
        (Value::ImageSize(ImageSizeValue(size)), ValueType::IntVector2) => {
            Value::IntVector2(IntVector2Value(glam::I64Vec2::new(
                size.width().into(),
                size.height().into(),
            )))
        }
        (Value::Position2D(Position2DValue(vector)), ValueType::Vector2)
        | (Value::Displacement2D(Displacement2DValue(vector)), ValueType::Vector2)
        | (Value::Direction2D(Direction2DValue(vector)), ValueType::Vector2)
        | (Value::Size2D(Size2DValue(vector)), ValueType::Vector2) => {
            Value::Vector2(Vector2Value(*vector))
        }
        (Value::IntVector2(IntVector2Value(vector)), ValueType::Vector2) => {
            Value::Vector2(Vector2Value(vector.as_dvec2()))
        }
        (Value::Position3D(Position3DValue(vector)), ValueType::Vector3)
        | (Value::Displacement3D(Displacement3DValue(vector)), ValueType::Vector3)
        | (Value::Direction3D(Direction3DValue(vector)), ValueType::Vector3) => {
            Value::Vector3(Vector3Value(*vector))
        }
        (Value::IntVector3(IntVector3Value(vector)), ValueType::Vector3) => {
            Value::Vector3(Vector3Value(vector.as_dvec3()))
        }
        (Value::IntVector4(IntVector4Value(vector)), ValueType::Vector4) => {
            Value::Vector4(Vector4Value(vector.as_dvec4()))
        }
        _ => return None,
    };
    Some(converted)
}

/// `None` for a value not of the ValueType the conversion was looked up for.
type StorageConversion = fn(&Value) -> Option<Value>;

/// Into the ValueType a shader stores a value of `from` as, which is no subtype
/// of it: the one table of them.
fn shader_storage(from: ValueType, to: ValueType) -> Option<StorageConversion> {
    let conversion: StorageConversion = match (from, to) {
        (ValueType::Bool, ValueType::Integer) => |value| match value {
            Value::Bool(BoolValue(value)) => Some(Value::Integer(IntegerValue(i64::from(*value)))),
            _ => None,
        },
        (ValueType::Event, ValueType::Integer) => |value| match value {
            Value::Event(value) => Some(Value::Integer(IntegerValue(if value.triggered() {
                1
            } else {
                0
            }))),
            _ => None,
        },
        (ValueType::Enum, ValueType::Integer) => |value| match value {
            Value::Enum(value) => Some(Value::Integer(IntegerValue(enum_as_int(value)))),
            _ => None,
        },
        // A distance, which code - a shader, a math expression - computes with as its number of
        // scene units.
        (ValueType::Length, ValueType::Number) => |value| match value {
            Value::Length(LengthValue(length)) => Some(Value::Number(NumberValue(*length))),
            _ => None,
        },
        (ValueType::Enum, ValueType::Number) => |value| match value {
            Value::Enum(value) => Some(Value::Number(NumberValue(enum_as_int(value) as f64))),
            _ => None,
        },
        // The shader's own storage of a colour, in its encoding: a wire reading a colour's channels
        // in a space it picks is a route (`ReadOut::Channels`, `367-Conversion Routes.md`).
        (ValueType::Color, ValueType::Vector4) => |value| match value {
            Value::Color(value) => Some(Value::Vector4(Vector4Value(glam::DVec4::new(
                value.r as f64,
                value.g as f64,
                value.b as f64,
                value.a as f64,
            )))),
            _ => None,
        },
        // TODO(Convert) graduates to a dedicated op carrying a component
        // config when one is needed. See `120-Convert Redesign.md`.
        (ValueType::Date, ValueType::Vector4) => |value| match value {
            Value::Date(value) => Some(Value::Vector4(Vector4Value(value.0))),
            _ => None,
        },
        _ => return None,
    };
    Some(conversion)
}

fn rounded(value: f64, rounding: Rounding) -> f64 {
    match rounding {
        Rounding::Round => value.round(),
        Rounding::Floor => value.floor(),
        Rounding::Ceil => value.ceil(),
    }
}

/// ACES fitted (Stephen Hill's fit of the RRT and ODT, BakingLab), from
/// linear light to linear light in [0, 1]. `encoding_conversion.wgsl`'s
/// `aces_fitted` is the same, per pixel.
pub(crate) fn aces_fitted(linear: [f32; 3]) -> [f32; 3] {
    const INPUT: [[f32; 3]; 3] = [
        [0.59719, 0.35458, 0.04823],
        [0.07600, 0.90834, 0.01566],
        [0.02840, 0.13383, 0.83777],
    ];
    const OUTPUT: [[f32; 3]; 3] = [
        [1.60475, -0.53108, -0.07367],
        [-0.10208, 1.10813, -0.00605],
        [-0.00327, -0.07276, 1.07602],
    ];
    let times = |matrix: [[f32; 3]; 3], vector: [f32; 3]| {
        matrix.map(|row| row[0] * vector[0] + row[1] * vector[1] + row[2] * vector[2])
    };
    let fitted = times(INPUT, linear).map(|channel| {
        let a = channel * (channel + 0.0245786) - 0.000090537;
        let b = channel * (0.983729 * channel + 0.432_951) + 0.238081;
        a / b
    });
    times(OUTPUT, fitted).map(|channel| channel.clamped(0., 1.))
}

/// What an enum off its list converts to, chosen to miss common valid enum
/// ints (0, -1). Only an enum read by its int (an ISF `long`) gets it: one of a
/// Rust type is read by its label (`ValueTypeStep::EnumPosition`), which errs instead.
// TODO(Convert) the guessed sentinel wants a representation rethink (an explicit
// off-list signal, not a magic int). See `120-Convert Redesign.md`. In the case of
// ISF we want a fallback int to match the spec.
const OFF_LIST_ENUM_INT: i64 = 87435468;

fn enum_as_int(value: &EnumValue) -> i64 {
    value.as_int().unwrap_or(OFF_LIST_ENUM_INT)
}

/// The position of `value`'s label among `labels`, whatever int it holds.
fn enum_position(value: &EnumValue, labels: &[&str]) -> Result<i64> {
    let label = value.as_str().with_context(|| {
        format!(
            "an option of {} has no label, only the int {:?}",
            labels.join(", "),
            value.as_int()
        )
    })?;
    let position = (labels.iter().position(|option| *option == label))
        .with_context(|| format!("'{label}' is no option of {}", labels.join(", ")))
        .fix("pick another option")?;
    Ok(i64::try_from(position)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{
        ColorSpaceId, Domain, Fit, FrequencyUnit, PercentageToNumber, ResolvedFit,
        ResolvedValueConversion, Tempo, TimeUnit, TruthThreshold, ValueRange,
    };
    use strum::IntoEnumIterator;

    fn op(to: DataType, value_type_step: Option<ValueTypeStep>) -> OpConvert {
        OpConvert {
            input: UntypedInputPin {
                from: Operand::Parameter(0),
            },
            to,
            conversion: ResolvedConversion {
                alpha: None,
                value: ResolvedValueConversion {
                    value_type_step,
                    fit: None,
                },
            },
        }
    }

    /// The route from `from` to `to`, each half as given or else its default.
    fn route_op(
        from: ValueType,
        to: DataType,
        out: Option<ReadOut>,
        into: Option<ReadIn>,
    ) -> OpConvert {
        let to_value_type = *to.as_slot().and_then(SlotType::single_value_type).unwrap();
        let route = ValueTypeStep::route_between(&from, &to_value_type)
            .and_then(|step| step.route())
            .unwrap();
        let route = Route {
            out: out.unwrap_or(route.out),
            into: into.unwrap_or(route.into),
            ..route
        };
        op(to, Some(ValueTypeStep::Route(route)))
    }

    fn number_of(value: &Value) -> Option<f64> {
        match value {
            Value::Integer(IntegerValue(integer)) => Some(*integer as f64),
            value => value.scalar(),
        }
    }


    fn implicit(value: Value, to: DataType) -> Result<Value> {
        let from = DataType::of_value(&value);
        let step = (from.as_slot().zip(to.as_slot()))
            .and_then(|(from, to)| ValueTypeStep::implicit_between(from, to))
            .unwrap_or(ValueTypeStep::ShaderStorage);
        op(to, Some(step)).converted(&value)
    }

    fn number(value: &Value) -> f64 {
        number_of(value).unwrap()
    }

    #[test]
    fn image_size_to_vec2() {
        let value = Value::ImageSize(ImageSizeValue(ImageSize::new(1920, 1080).unwrap()));
        assert_eq!(
            implicit(value, DataType::VECTOR2).unwrap(),
            Value::Vector2(Vector2Value(glam::DVec2::new(1920.0, 1080.0)))
        );
    }

    #[test]
    fn unsupported_pair_errors() {
        let value = Value::Path(PathValue::new("a/b.png"));
        assert!(implicit(value, DataType::ANY_IMAGE).is_err());
        assert!(!is_convertible(&DataType::PATH, &DataType::NUMBER));
    }

    #[test]
    /// Each kind of number reads as a bool, and a bool as each.
    fn a_bool_reads_as_one_or_zero_and_a_number_as_true_above_the_threshold() {
        let to_integer = |value| {
            route_op(ValueType::Bool, DataType::INTEGER, None, None)
                .converted(&Value::Bool(BoolValue(value)))
                .unwrap()
        };
        assert_eq!(to_integer(true), Value::Integer(IntegerValue(1)));
        assert_eq!(to_integer(false), Value::Integer(IntegerValue(0)));
        let to_bool = |value: Value| {
            route_op(
                value.value_type(),
                DataType::BOOL,
                None,
                Some(ReadIn::AboveThreshold(TruthThreshold::DEFAULT)),
            )
            .converted(&value)
            .unwrap()
        };
        assert_eq!(
            to_bool(Value::Integer(IntegerValue(1))),
            Value::Bool(BoolValue(true))
        );
        assert_eq!(
            to_bool(Value::Percentage(PercentageValue(0.4))),
            Value::Bool(BoolValue(false))
        );
        assert_eq!(
            to_bool(Value::Number(NumberValue(0.6))),
            Value::Bool(BoolValue(true))
        );
    }

    #[test]
    fn bool_converts_to_int_zero_or_one() {
        let to_int = |bool| implicit(Value::Bool(BoolValue(bool)), DataType::INTEGER).unwrap();
        assert_eq!(to_int(true), Value::Integer(IntegerValue(1)));
        assert_eq!(to_int(false), Value::Integer(IntegerValue(0)));
    }

    /// An off-list enum (no `as_int`) converts to the sentinel that drives the
    /// shader's `else` branch, rather than erroring or defaulting to 0/-1.
    #[test]
    fn off_list_enum_converts_to_the_sentinel_int() {
        let off_list = EnumValue::label_only("not-a-real-option");
        assert!(off_list.as_int().is_none());
        assert_eq!(
            implicit(Value::Enum(off_list), DataType::INTEGER).unwrap(),
            Value::Integer(IntegerValue(OFF_LIST_ENUM_INT))
        );
    }

    const KEEP_BY: &[&str] = &["Alpha", "Brightness", "All"];

    fn enum_position_of(value: EnumValue) -> Result<Value> {
        op(
            DataType::INTEGER,
            Some(ValueTypeStep::EnumPosition(KEEP_BY)),
        )
        .converted(&Value::Enum(value))
    }

    #[test]
    fn an_enum_label_converts_to_its_position() {
        assert_eq!(
            enum_position_of(EnumValue::label_only("Brightness")).unwrap(),
            Value::Integer(IntegerValue(1))
        );
    }

    /// A value saved when `Alpha` was third keeps that int: the label decides.
    #[test]
    fn an_enum_position_ignores_a_stale_int() {
        let options = [EnumOption {
            as_int: 2,
            as_string: "Alpha".to_owned(),
            shown_as: None,
        }];
        assert_eq!(
            enum_position_of(EnumValue::from_index(0, &options).unwrap()).unwrap(),
            Value::Integer(IntegerValue(0))
        );
    }

    #[test]
    fn an_enum_position_errs_on_a_label_that_is_no_option() {
        assert!(enum_position_of(EnumValue::label_only("Hue")).is_err());
        assert!(enum_position_of(EnumValue::from_int(1, &[])).is_err());
    }

    /// A subtype two steps up still converts: an integer read as a grey, 1
    /// as white.
    #[test]
    fn a_subtype_converts_through_every_step() {
        assert!(is_convertible(&DataType::INTEGER, &DataType::COLOR));
        let Value::Color(white) =
            implicit(Value::Integer(IntegerValue(1)), DataType::COLOR).unwrap()
        else {
            panic!("an integer read as a colour is one");
        };
        for channel in white.channels() {
            assert!((channel - 1.).abs() < 1e-6, "{white:?}");
        }
    }

    /// An opacity read as a colour is white at that alpha, never the opaque grey of its number,
    /// and read as a number is that number.
    #[test]
    fn an_opacity_is_white_at_its_alpha() {
        assert_eq!(
            implicit(Value::Opacity(OpacityValue(0.25)), DataType::COLOR).unwrap(),
            Value::Color(ColorValue::new(1., 1., 1., 0.25))
        );
        assert_eq!(
            implicit(Value::Opacity(OpacityValue(0.25)), DataType::NUMBER).unwrap(),
            Value::Number(NumberValue(0.25))
        );
    }

    /// Every supertype a ValueType declares, which the compiler converts it to
    /// by itself, is one a value of it converts to, or the one it is held as
    /// (`ValueType::held_as`).
    #[test]
    fn every_supertype_is_a_step_a_value_takes() {
        for value_type in ValueType::iter() {
            for &(supertype, reading) in value_type.supertypes() {
                let Some(sample) = Value::default_of_value_type(value_type) else {
                    panic!("no {value_type:?} value to convert to {supertype:?}");
                };
                assert!(
                    value_type.held_as() == supertype
                        || subtype_step(&sample, (supertype, reading)).is_some(),
                    "a {value_type:?} value does not convert to {supertype:?}"
                );
            }
        }
    }

    /// A number read as a Percentage is a Percentage - not a number labelled as one - kept as
    /// it is, or fitted into [0, 1] as its wire chooses.
    #[test]
    fn a_number_read_as_a_percentage_is_one() {
        let mut as_percentage = route_op(ValueType::Number, DataType::PERCENTAGE, None, None);
        assert_eq!(
            as_percentage
                .converted(&Value::Number(NumberValue(1.2)))
                .unwrap(),
            Value::Percentage(PercentageValue(1.2)),
            "120% of its range"
        );
        as_percentage.conversion.value.fit =
            Some(ResolvedFit::new(Fit::Clamp, &Domain::UNIT, ValueType::Percentage).unwrap());
        assert_eq!(
            as_percentage
                .converted(&Value::Number(NumberValue(3.)))
                .unwrap(),
            Value::Percentage(PercentageValue(1.))
        );
        assert_eq!(
            as_percentage
                .converted(&Value::Integer(IntegerValue(0)))
                .unwrap(),
            Value::Percentage(PercentageValue(0.))
        );
    }

    /// What reaches a number is read as a length of the same value; a bool through its number.
    /// A length reads back as its number, a vector as a position of the same components.
    #[test]
    fn the_same_numbers_read_as_another_value_type() {
        for (value, length) in [
            (Value::Number(NumberValue(0.5)), 0.5),
            (Value::Integer(IntegerValue(3)), 3.),
            (Value::Bool(BoolValue(true)), 1.),
        ] {
            assert_eq!(
                route_op(value.value_type(), DataType::LENGTH, None, None)
                    .converted(&value)
                    .unwrap(),
                Value::Length(LengthValue(length))
            );
        }
        assert_eq!(
            route_op(ValueType::Length, DataType::NUMBER, None, None)
                .converted(&Value::Length(LengthValue(-2.)))
                .unwrap(),
            Value::Number(NumberValue(-2.))
        );
        let vector = glam::DVec2::new(3., -4.);
        assert_eq!(
            route_op(ValueType::Vector2, DataType::Slot(SlotType::single(ValueType::Position2D)), None, None)
                .converted(&Value::Vector2(Vector2Value(vector)))
                .unwrap(),
            Value::Position2D(Position2DValue(vector))
        );
        assert_eq!(
            route_op(ValueType::Displacement2D, DataType::Slot(SlotType::single(ValueType::Direction2D)), None, None)
                .converted(&Value::Displacement2D(Displacement2DValue(vector)))
                .unwrap(),
            Value::Direction2D(Direction2DValue(glam::DVec2::new(0.6, -0.8))),
            "normalized"
        );
        assert_eq!(
            route_op(ValueType::Vector2, DataType::IMAGE_SIZE, None, None)
                .converted(&Value::Vector2(Vector2Value(glam::DVec2::new(2.4, -1.))))
                .unwrap(),
            Value::ImageSize(ImageSizeValue(ImageSize::new(2, 1).unwrap())),
            "rounded, at least 1"
        );
    }

    /// A colour's channels read in the space the wire picks, its alpha the fourth, and read back
    /// into it.
    #[test]
    fn a_colour_reads_as_its_channels_and_back() {
        let colour = Value::Color(ColorValue::new(0.5, 1., 0., 0.25));
        let in_srgb = route_op(ValueType::Color, DataType::VECTOR4, None, None)
            .converted(&colour)
            .unwrap();
        assert_eq!(
            in_srgb,
            Value::Vector4(Vector4Value(glam::DVec4::new(0.5, 1., 0., 0.25)))
        );
        let Value::Vector3(Vector3Value(linear)) = route_op(
            ValueType::Color,
            DataType::VECTOR3,
            Some(ReadOut::Channels(ColorSpaceId::LinearSrgb)),
            None,
        )
        .converted(&colour)
        .unwrap() else {
            panic!("a Vector3")
        };
        assert!((linear.x - 0.214).abs() < 1e-3, "{linear:?}");
        let Value::Color(back) = route_op(ValueType::Vector4, DataType::COLOR, None, None)
            .converted(&in_srgb)
            .unwrap()
        else {
            panic!("a Color")
        };
        assert!((back.r - 0.5).abs() < 1e-5 && (back.g - 1.).abs() < 1e-5, "{back:?}");
        assert_eq!(back.a, 0.25);
    }

    /// A time point reads into an angle in seconds, then in turns: a turn a second.
    #[test]
    fn a_route_reads_both_halves() {
        let Value::Angle(AngleValue(radians)) =
            route_op(ValueType::TimePoint, DataType::ANGLE, None, None)
                .converted(&Value::TimePoint(TimePointValue::from_seconds_f64(0.25)))
                .unwrap()
        else {
            panic!("an Angle")
        };
        assert!((radians - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let in_bpm = route_op(
            ValueType::Frequency,
            DataType::NUMBER,
            Some(ReadOut::InFrequencyUnit(FrequencyUnit::Bpm)),
            None,
        )
        .converted(&Value::Frequency(FrequencyValue(2.)))
        .unwrap();
        assert_eq!(in_bpm, Value::Number(NumberValue(120.)));
        let degrees = route_op(
            ValueType::Angle,
            DataType::NUMBER,
            Some(ReadOut::InAngleUnit(AngleUnit::Degrees)),
            None,
        )
        .converted(&Value::Angle(AngleValue(std::f64::consts::PI)))
        .unwrap();
        assert!((number(&degrees) - 180.).abs() < 1e-9);
    }

    /// A step giving a value of another ValueType than the target's is a bug of
    /// the graph's, refused rather than passed on mislabelled.
    #[test]
    fn a_result_of_another_kind_is_refused() {
        let unconverted = op(DataType::PERCENTAGE, None);
        assert!(
            unconverted
                .converted(&Value::Number(NumberValue(0.5)))
                .is_err()
        );
    }

    #[test]
    fn a_value_type_step_is_verified_against_both_kinds() {
        let verify = |from, to, step: Option<ValueTypeStep>| {
            verify_value_type_step(&from, &to, step.as_ref())
        };
        assert!(
            verify(
                DataType::NUMBER,
                DataType::PERCENTAGE,
                ValueTypeStep::between(&ValueType::Number, &ValueType::Percentage)
            )
            .is_ok()
        );
        assert!(verify(DataType::NUMBER, DataType::PERCENTAGE, None).is_err());
        let rounding = route_op(ValueType::Number, DataType::INTEGER, None, None)
            .conversion
            .value
            .value_type_step;
        assert!(verify(DataType::NUMBER, DataType::INTEGER, rounding).is_ok());
        assert!(verify(DataType::TEXT, DataType::INTEGER, rounding).is_err());
        assert!(
            verify(
                DataType::BOOL,
                DataType::INTEGER,
                Some(ValueTypeStep::ShaderStorage)
            )
            .is_ok()
        );
    }

    #[test]
    fn rounds_each_way_keeping_the_sign() {
        let to_int = |value: f64, rounding| {
            route_op(
                ValueType::Number,
                DataType::INTEGER,
                None,
                Some(ReadIn::Rounded(rounding)),
            )
            .converted(&Value::Number(NumberValue(value)))
                .unwrap()
        };
        assert_eq!(
            to_int(2.6, Rounding::Floor),
            Value::Integer(IntegerValue(2))
        );
        assert_eq!(to_int(2.4, Rounding::Ceil), Value::Integer(IntegerValue(3)));
        assert_eq!(
            to_int(2.4, Rounding::Round),
            Value::Integer(IntegerValue(2))
        );
        assert_eq!(
            to_int(-2.6, Rounding::Floor),
            Value::Integer(IntegerValue(-3))
        );
        assert_eq!(
            to_int(-2.6, Rounding::Ceil),
            Value::Integer(IntegerValue(-2))
        );
    }

    /// A percentage read as a number, or as the other percentage, is remapped into a value of the
    /// target's ValueType.
    #[test]
    fn a_percentage_is_remapped_into_the_target_s_value_type() {
        let onto_two_to_five = route_op(
            ValueType::Percentage,
            DataType::NUMBER,
            Some(ReadOut::OfRange(PercentageToNumber::Remap(ValueRange::new(
                2., 5.,
            )))),
            None,
        );
        for (percentage, number) in [(0., 2.), (1., 5.)] {
            assert_eq!(
                onto_two_to_five
                    .converted(&Value::Percentage(PercentageValue(percentage)))
                    .unwrap(),
                Value::Number(NumberValue(number))
            );
        }
        let into_percentage = route_op(ValueType::SignedPercentage, DataType::PERCENTAGE, None, None);
        assert_eq!(
            into_percentage
                .converted(&Value::SignedPercentage(SignedPercentageValue(0.)))
                .unwrap(),
            Value::Percentage(PercentageValue(0.5))
        );
    }

    /// ACES fitted maps a linear white of 1 to about 0.62, and keeps a
    /// bright highlight under 1 rather than clipping it.
    #[test]
    fn aces_tonemaps_known_values() {
        let [white, ..] = aces_fitted([1., 1., 1.]);
        assert!((white - 0.619).abs() < 1e-3, "{white}");
        assert_eq!(aces_fitted([0., 0., 0.]), [0., 0., 0.]);
        let [bright, ..] = aces_fitted([100., 100., 100.]);
        assert!(bright > 0.99 && bright <= 1.);
        let tonemap = route_op(ValueType::Radiance, DataType::COLOR, None, None);
        let Value::Color(color) = tonemap
            .converted(&Value::Radiance(RadianceValue::new(4., 0., 0., 0.5)))
            .unwrap()
        else {
            panic!("a Color")
        };
        assert!(color.r > 0. && color.r <= 1.);
        assert_eq!(color.a, 0.5, "its alpha untouched");
    }

    /// A `Color` read as `Radiance` is the light it shows: sRGB decoded,
    /// 1 staying 1, an overshoot kept.
    #[test]
    fn a_display_colour_widens_into_the_light_it_shows() {
        let Value::Radiance(light) = implicit(
            Value::Color(ColorValue::new(0.5, 1., 2., 0.25)),
            DataType::RADIANCE,
        )
        .unwrap() else {
            panic!("Radiance")
        };
        assert!((light.r - 0.214).abs() < 1e-3, "{light:?}");
        assert!((light.g - 1.).abs() < 1e-6);
        assert!(light.b > 1., "an overshoot is kept");
        assert_eq!(light.a, 0.25);
    }

    /// Clamped, `Radiance` keeps its in-range channels as they are, encoded, and
    /// clips the others, unlike the tonemap.
    #[test]
    fn light_clamped_into_a_display_colour_clips() {
        let clamp = route_op(
            ValueType::Radiance,
            DataType::COLOR,
            None,
            Some(ReadIn::ShownAsColor(RadianceToColor::Clamp)),
        );
        let Value::Color(color) = clamp
            .converted(&Value::Radiance(RadianceValue::new(4., 0.5, 0., 1.)))
            .unwrap()
        else {
            panic!("a Color")
        };
        assert!((color.r - 1.).abs() < 1e-6, "{color:?}");
        assert!((color.g - 0.735).abs() < 1e-3, "{color:?}");
        assert_eq!([color.b, color.a], [0., 1.]);
    }

    #[test]
    fn a_duration_reads_in_minutes_and_beats() {
        let in_unit = |unit| {
            number(
                &route_op(
                    ValueType::Duration,
                    DataType::NUMBER,
                    Some(ReadOut::InTimeUnit(unit)),
                    None,
                )
                .converted(&Value::Duration(DurationValue::from_seconds_f64(90.)))
                    .unwrap(),
            )
        };
        assert_eq!(in_unit(TimeUnit::Minutes), 1.5);
        assert_eq!(in_unit(TimeUnit::Beats(Tempo::DEFAULT)), 180.);
        assert_eq!(in_unit(TimeUnit::Milliseconds), 90_000.);
    }

    #[test]
    fn a_number_reads_as_a_duration_of_its_unit() {
        let seconds = |unit, number| {
            let converted = route_op(
                ValueType::Number,
                DataType::DURATION,
                None,
                Some(ReadIn::InTimeUnit(unit)),
            )
            .converted(&Value::Number(NumberValue(number)))
                .unwrap();
            let Value::Duration(duration) = converted else {
                panic!("a Duration")
            };
            duration.in_seconds_f64()
        };
        assert_eq!(seconds(TimeUnit::Seconds, 2.5), 2.5);
        assert_eq!(seconds(TimeUnit::Minutes, 1.5), 90.);
        assert_eq!(seconds(TimeUnit::Beats(Tempo::DEFAULT), 180.), 90.);
        assert_eq!(seconds(TimeUnit::Milliseconds, 250.), 0.25);
    }

    #[test]
    fn a_number_reads_as_an_angle_of_its_unit() {
        let radians = |unit, number| {
            let converted = route_op(
                ValueType::Number,
                DataType::ANGLE,
                None,
                Some(ReadIn::InAngleUnit(unit)),
            )
            .converted(&Value::Number(NumberValue(number)))
                .unwrap();
            let Value::Angle(AngleValue(radians)) = converted else {
                panic!("an Angle")
            };
            radians
        };
        let half_turn = std::f64::consts::PI;
        assert!((radians(AngleUnit::Turns, 0.5) - half_turn).abs() < 1e-12);
        assert!((radians(AngleUnit::Degrees, 180.) - half_turn).abs() < 1e-12);
        assert_eq!(radians(AngleUnit::Radians, 2.), 2.);
    }

    /// An image size is never 0, even rounded down from a collapsed layout.
    #[test]
    fn a_size_rounds_into_an_image_size_never_zero() {
        let size = |width, height, rounding| {
            route_op(
                ValueType::Size2D,
                DataType::IMAGE_SIZE,
                None,
                Some(ReadIn::Rounded(rounding)),
            )
            .converted(&Value::Size2D(Size2DValue(glam::DVec2::new(width, height))))
            .unwrap()
        };
        assert_eq!(
            size(0.2, 7.5, Rounding::Floor),
            Value::ImageSize(ImageSizeValue(ImageSize::new(1, 7).unwrap()))
        );
        assert_eq!(
            size(0., -3., Rounding::Round),
            Value::ImageSize(ImageSizeValue(ImageSize::new(1, 1).unwrap()))
        );
    }

    /// A grey is an Oklab lightness both ways: a level read as a grey and back is unchanged, and
    /// 0.5 is the grey that looks halfway, Oklab's lightness 0.5 - not linear light's 0.5, which
    /// looks far lighter.
    #[test]
    fn a_grey_is_its_oklab_lightness_both_ways() {
        let grey = op(DataType::COLOR, Some(ValueTypeStep::Subtype));
        let lightness = route_op(ValueType::Color, DataType::NUMBER, None, None);
        for level in [0., 0.2, 0.5, 0.9, 1.] {
            let colour = grey.converted(&Value::Number(NumberValue(level))).unwrap();
            let Value::Color(encoded) = colour else {
                panic!("a {colour:?} out");
            };
            let linear = [encoded.r, encoded.g, encoded.b].map(srgb_channel_to_linear);
            let [l, a, b] = oklab_from_linear_srgb(linear);
            assert!((f64::from(l) - level).abs() < 1e-4, "{level}: L {l}");
            assert!(a.abs() < 1e-4 && b.abs() < 1e-4, "{level}: a grey");
            let back = number(&lightness.converted(&colour).unwrap());
            assert!((back - level).abs() < 1e-4, "{level} came back as {back}");
        }
    }

    /// The parts apply in order: the alpha removed before the colour is
    /// read, the domain fitted after.
    #[test]
    fn a_colour_with_alpha_is_composited_read_and_clamped() {
        let mut lightness = route_op(
            ValueType::Color,
            DataType::PERCENTAGE,
            Some(ReadOut::ColorAsNumber(ColorToNumber::Lightness)),
            None,
        );
        lightness.conversion.alpha = Some(AlphaRemoval::CompositeOverBlack);
        lightness.conversion.value.fit = Some(ResolvedFit::Clamp {
            min: 0.0.into(),
            max: 1.0.into(),
        });
        let transparent_white = Value::Color(ColorValue::new(5., 5., 5., 0.));
        assert_eq!(
            lightness.converted(&transparent_white).unwrap(),
            Value::Percentage(PercentageValue(0.)),
            "over black"
        );
        let opaque_bright = Value::Color(ColorValue::new(5., 5., 5., 1.));
        assert_eq!(
            lightness.converted(&opaque_bright).unwrap(),
            Value::Percentage(PercentageValue(1.)),
            "clamped"
        );
    }
}
