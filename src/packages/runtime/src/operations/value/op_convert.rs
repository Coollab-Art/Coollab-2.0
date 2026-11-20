use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::*;
use slots::{
    ColorToNumber, ColorToSdrColor, FitToDomain, FrequencyUnit, KindConversion, NormalizedToNumber,
    Rounding, SlotType, TimeUnit, TypeKind,
};
use utils::ImageSize;

/// A value converted into a `to`: its alpha removed, its kind converted,
/// then fitted into a domain, each part present only where the conversion
/// needs it (`slots::Conversion`). Each part is matched exhaustively, so a
/// new conversion is a compile error until it is performed here. A subtype
/// or a stored kind (`KindConversion::Subtype`, `Stored`) converts the one
/// way there is, `ImageSize` -> `Vector2` so a float uniform can read an
/// integer size. See `97-ImageSize Value and Conversions.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvert {
    pub label: Option<String>,
    pub input: UntypedInputPin,
    pub to: DataType,
    pub kind: Option<KindConversion>,
    pub alpha: Option<AlphaRemoval>,
    pub domain: Option<FitToDomain>,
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
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

impl OpConvert {
    /// `value` as the op converts it.
    pub fn converted(&self, value: &Value) -> Result<Value> {
        let without_alpha = match self.alpha {
            Some(removal) => without_alpha(value, removal)?,
            None => value.clone(),
        };
        let converted = match &self.kind {
            Some(kind) => converted_kind(&without_alpha, kind, &self.to)?,
            None => without_alpha,
        };
        match &self.domain {
            Some(fit) => fitted(&converted, fit),
            None => Ok(converted),
        }
        .with_internal_context(|| {
            format!(
                "converting a {:?} value to {:?}",
                DataType::of_value(value),
                self.to
            )
        })
    }
}

/// Whether a value of `from` converts to `to` the one way there is: a
/// subtype's, or into the kind a shader stores it as. Lets the compiler
/// reject an impossible conversion at codegen time rather than at frame
/// time.
pub fn is_convertible(from: &DataType, to: &DataType) -> bool {
    let (Some(from), Some(to)) = (from.as_slot(), to.as_slot()) else {
        return false;
    };
    let (Some(from_kind), Some(to_kind)) = (from.single_kind(), to.single_kind()) else {
        return false;
    };
    from.is_subtype_of(to) || stored(*from_kind, *to_kind).is_some()
}

/// The kind conversion `is_convertible` asks: a subtype's when there is
/// one, else into the kind a shader stores it as.
pub fn canonical_kind_conversion(from: &DataType, to: &DataType) -> KindConversion {
    let is_subtype =
        matches!((from.as_slot(), to.as_slot()), (Some(from), Some(to)) if from.is_subtype_of(to));
    if is_subtype {
        KindConversion::Subtype
    } else {
        KindConversion::Stored
    }
}

fn without_alpha(value: &Value, removal: AlphaRemoval) -> Result<Value> {
    let removed = |color: &ColorValue| {
        let [r, g, b, a] =
            removal.removed_from([color.r, color.g, color.b, color.a], ColorSpace::Srgb);
        ColorValue::new(r, g, b, a)
    };
    match value {
        Value::Color(color) => Ok(Value::Color(removed(color))),
        Value::SdrColor(SdrColorValue(color)) => Ok(Value::SdrColor(SdrColorValue(removed(color)))),
        other => Err(internal_error!(
            "a {:?} value has no alpha to remove",
            DataType::of_value(other)
        )),
    }
}

fn converted_kind(value: &Value, kind: &KindConversion, to: &DataType) -> Result<Value> {
    let to_kind = *to
        .as_slot()
        .and_then(SlotType::single_kind)
        .with_internal_context(|| format!("converting a value into a {to:?}, which is no value"))?;
    let converted = match kind {
        KindConversion::Subtype => widened(value.clone(), to_kind),
        KindConversion::Stored => {
            stored(kind_of(value)?, to_kind).and_then(|convert| convert(value))
        }
        KindConversion::NumberToInteger(rounding) => {
            number_of(&widened_to(value, TypeKind::Number)?)
                .map(|number| Value::Integer(IntegerValue(rounded(number, *rounding) as i64)))
        }
        KindConversion::NormalizedToNumber(reading) => match value {
            Value::Normalized(NormalizedValue(normalized)) => number_as(
                to_kind,
                match reading {
                    NormalizedToNumber::AsIs => *normalized,
                    NormalizedToNumber::Remap(range) => {
                        range.min + normalized * (range.max - range.min)
                    }
                },
            ),
            _ => None,
        },
        KindConversion::ColorToSdrColor(reading) => {
            let Value::Color(color) = widened_to(value, TypeKind::Color)? else {
                return Err(internal_error!("a colour widened into something else"));
            };
            let [r, g, b] = match reading {
                ColorToSdrColor::Clamp => {
                    [color.r, color.g, color.b].map(|channel| channel.clamp(0., 1.))
                }
                ColorToSdrColor::Tonemap => {
                    let linear = [color.r, color.g, color.b]
                        .map(|channel| ColorSpace::Srgb.channel_to_linear(channel));
                    aces_fitted(linear).map(|channel| ColorSpace::Srgb.channel_from_linear(channel))
                }
            };
            Some(Value::SdrColor(SdrColorValue(ColorValue::new(
                r, g, b, color.a,
            ))))
        }
        KindConversion::ColorToNumber(reading) => {
            let color = match value {
                Value::Color(color) | Value::SdrColor(SdrColorValue(color)) => *color,
                _ => return Err(internal_error!("only a colour is read as a number")),
            };
            let [r, g, b] = [color.r, color.g, color.b]
                .map(|channel| ColorSpace::Srgb.channel_to_linear(channel));
            let number = match reading {
                ColorToNumber::Luminance => 0.2126 * r + 0.7152 * g + 0.0722 * b,
                ColorToNumber::Average => (r + g + b) / 3.,
            };
            number_as(to_kind, f64::from(number))
        }
        KindConversion::DurationToNumber(unit) => match value {
            Value::Duration(duration) => {
                number_as(to_kind, in_unit(duration.in_seconds_f64(), *unit))
            }
            _ => None,
        },
        KindConversion::TimePointToNumber(unit) => match value {
            Value::TimePoint(time) => number_as(to_kind, in_unit(time.in_seconds_f64(), *unit)),
            _ => None,
        },
        KindConversion::FrequencyToNumber(unit) => match value {
            Value::Frequency(FrequencyValue(hertz)) => number_as(
                to_kind,
                match unit {
                    FrequencyUnit::Hertz => *hertz,
                    FrequencyUnit::Bpm => hertz * 60.,
                },
            ),
            _ => None,
        },
        KindConversion::Size2DToImageSize(rounding) => match value {
            Value::Size2D(Size2DValue(size)) => {
                // At least 1: every consumer of an image size allocates.
                let axis =
                    |length: f64| rounded(length, *rounding).clamp(1., f64::from(u32::MAX)) as u32;
                Some(Value::ImageSize(ImageSizeValue(ImageSize::new(
                    axis(size.x),
                    axis(size.y),
                )?)))
            }
            _ => None,
        },
    };
    converted.with_internal_context(|| {
        format!(
            "no {kind:?} from a {:?} value to a {to:?}",
            DataType::of_value(value)
        )
    })
}

fn kind_of(value: &Value) -> Result<TypeKind> {
    DataType::of_value(value)
        .as_slot()
        .and_then(SlotType::single_kind)
        .copied()
        .internal_context("a value of no kind")
}

fn widened_to(value: &Value, kind: TypeKind) -> Result<Value> {
    widened(value.clone(), kind).with_internal_context(|| {
        format!(
            "a {:?} value is no subtype of {kind:?}",
            DataType::of_value(value)
        )
    })
}

/// `value` converted to `kind`, a superkind of its own, one subtype step at
/// a time.
fn widened(value: Value, kind: TypeKind) -> Option<Value> {
    let own = kind_of(&value).ok()?;
    if own == kind {
        return Some(value);
    }
    let step = own
        .superkinds()
        .iter()
        .find(|superkind| superkind.is_subkind_of(&kind))?;
    widened(subtype_step(&value, *step)?, kind)
}

/// `value` as a value of `superkind`, one of its kind's superkinds:
/// `None` for any other.
fn subtype_step(value: &Value, superkind: TypeKind) -> Option<Value> {
    let grey = |level: f32| ColorValue::new(level, level, level, 1.);
    let converted = match (value, superkind) {
        (Value::Integer(IntegerValue(integer)), TypeKind::Number) => {
            Value::Number(NumberValue(*integer as f64))
        }
        (Value::Normalized(NormalizedValue(level)), TypeKind::SdrColor) => {
            Value::SdrColor(SdrColorValue(grey(*level as f32)))
        }
        (Value::Number(NumberValue(level)), TypeKind::Color) => Value::Color(grey(*level as f32)),
        (Value::SdrColor(SdrColorValue(color)), TypeKind::Color) => Value::Color(*color),
        (Value::Text(TextValue(text)), TypeKind::RichText) => Value::RichText(RichTextValue(
            text.chars()
                .map(|character| RichChar {
                    character,
                    ..RichChar::default()
                })
                .collect(),
        )),
        (Value::ImageSize(ImageSizeValue(size)), TypeKind::Size2D) => Value::Size2D(Size2DValue(
            glam::DVec2::new(f64::from(size.width()), f64::from(size.height())),
        )),
        (Value::ImageSize(ImageSizeValue(size)), TypeKind::IntVector2) => {
            Value::IntVector2(IntVector2Value(glam::I64Vec2::new(
                size.width().into(),
                size.height().into(),
            )))
        }
        (Value::Position2D(Position2DValue(vector)), TypeKind::Vector2)
        | (Value::Displacement2D(Displacement2DValue(vector)), TypeKind::Vector2)
        | (Value::Direction2D(Direction2DValue(vector)), TypeKind::Vector2)
        | (Value::Size2D(Size2DValue(vector)), TypeKind::Vector2) => {
            Value::Vector2(Vector2Value(*vector))
        }
        (Value::IntVector2(IntVector2Value(vector)), TypeKind::Vector2) => {
            Value::Vector2(Vector2Value(vector.as_dvec2()))
        }
        (Value::Position3D(Position3DValue(vector)), TypeKind::Vector3)
        | (Value::Direction3D(Direction3DValue(vector)), TypeKind::Vector3) => {
            Value::Vector3(Vector3Value(*vector))
        }
        (Value::IntVector3(IntVector3Value(vector)), TypeKind::Vector3) => {
            Value::Vector3(Vector3Value(vector.as_dvec3()))
        }
        (Value::IntVector4(IntVector4Value(vector)), TypeKind::Vector4) => {
            Value::Vector4(Vector4Value(vector.as_dvec4()))
        }
        _ => return None,
    };
    Some(converted)
}

/// `None` for a value not of the kind the conversion was looked up for.
type Stored = fn(&Value) -> Option<Value>;

/// Into the kind a shader stores a value of `from` as, which is no subtype
/// of it: the one table of them.
fn stored(from: TypeKind, to: TypeKind) -> Option<Stored> {
    let conversion: Stored = match (from, to) {
        (TypeKind::Bool, TypeKind::Number) => |value| match value {
            Value::Bool(value) => Some(Value::Number(NumberValue(if value.0 { 1. } else { 0. }))),
            _ => None,
        },
        (TypeKind::Bool, TypeKind::Integer) => |value| match value {
            Value::Bool(value) => Some(Value::Integer(IntegerValue(if value.0 { 1 } else { 0 }))),
            _ => None,
        },
        (TypeKind::Event, TypeKind::Integer) => |value| match value {
            Value::Event(value) => Some(Value::Integer(IntegerValue(if value.triggered() {
                1
            } else {
                0
            }))),
            _ => None,
        },
        (TypeKind::Enum, TypeKind::Integer) => |value| match value {
            Value::Enum(value) => Some(Value::Integer(IntegerValue(enum_as_int(value)))),
            _ => None,
        },
        (TypeKind::Enum, TypeKind::Number) => |value| match value {
            Value::Enum(value) => Some(Value::Number(NumberValue(enum_as_int(value) as f64))),
            _ => None,
        },
        // TODO(Convert) graduates to a dedicated op carrying a colorspace
        // config when one is needed. See `120-Convert Redesign.md`.
        (TypeKind::Color, TypeKind::Vector4) => |value| match value {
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
        (TypeKind::Date, TypeKind::Vector4) => |value| match value {
            Value::Date(value) => Some(Value::Vector4(Vector4Value(value.0))),
            _ => None,
        },
        _ => return None,
    };
    Some(conversion)
}

/// A value of `kind`, read from or written as a number: `None` for a kind
/// that is no number.
fn number_as(kind: TypeKind, number: f64) -> Option<Value> {
    Some(match kind {
        TypeKind::Number => Value::Number(NumberValue(number)),
        TypeKind::Normalized => Value::Normalized(NormalizedValue(number)),
        TypeKind::SignedNormalized => Value::SignedNormalized(SignedNormalizedValue(number)),
        TypeKind::Phase => Value::Phase(PhaseValue(number)),
        TypeKind::Angle => Value::Angle(AngleValue(number)),
        TypeKind::Length => Value::Length(LengthValue(number)),
        TypeKind::Frequency => Value::Frequency(FrequencyValue(number)),
        TypeKind::Depth => Value::Depth(DepthValue(number)),
        TypeKind::RelativeDepth => Value::RelativeDepth(RelativeDepthValue(number)),
        TypeKind::Integer => Value::Integer(IntegerValue(number.round() as i64)),
        _ => return None,
    })
}

fn number_of(value: &Value) -> Option<f64> {
    Some(match value {
        Value::Number(NumberValue(number))
        | Value::Normalized(NormalizedValue(number))
        | Value::SignedNormalized(SignedNormalizedValue(number))
        | Value::Phase(PhaseValue(number))
        | Value::Angle(AngleValue(number))
        | Value::Length(LengthValue(number))
        | Value::Frequency(FrequencyValue(number))
        | Value::Depth(DepthValue(number))
        | Value::RelativeDepth(RelativeDepthValue(number)) => *number,
        Value::Integer(IntegerValue(integer)) => *integer as f64,
        _ => return None,
    })
}

/// `value` fitted into its domain, as a value of the same kind.
fn fitted(value: &Value, fit: &FitToDomain) -> Result<Value> {
    let kind = kind_of(value)?;
    let number = number_of(value)
        .with_internal_context(|| format!("a {kind:?} value has no domain to fit into"))?;
    number_as(kind, fit.fitted(number, kind == TypeKind::Integer))
        .with_internal_context(|| format!("a {kind:?} value has no domain to fit into"))
}

/// A float cast saturates at the integer bounds, and NaN becomes 0.
fn rounded(value: f64, rounding: Rounding) -> f64 {
    match rounding {
        Rounding::Round => value.round(),
        Rounding::Floor => value.floor(),
        Rounding::Ceil => value.ceil(),
    }
}

fn in_unit(seconds: f64, unit: TimeUnit) -> f64 {
    match unit {
        TimeUnit::Seconds => seconds,
        TimeUnit::Milliseconds => seconds * 1000.,
        TimeUnit::Minutes => seconds / 60.,
        TimeUnit::Beats(tempo) => seconds * tempo.0 / 60.,
    }
}

/// ACES fitted (Stephen Hill's fit of the RRT and ODT, BakingLab), from
/// linear light to linear light in [0, 1]. `texel_conversion.wgsl`'s
/// `aces_fitted` is the same, per pixel.
pub fn aces_fitted(linear: [f32; 3]) -> [f32; 3] {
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
    times(OUTPUT, fitted).map(|channel| channel.clamp(0., 1.))
}

/// What an enum off its list converts to, chosen to miss common valid enum
/// ints (0, -1).
// TODO(Convert) the guessed sentinel wants a representation rethink (an explicit
// off-list signal, not a magic int) - likely a dedicated `DtnConvert*` node when
// that lands. See `120-Convert Redesign.md`. Also in the case of ISF we want a
// fallback int to match the spec, but probably in other cases this should just
// be an Error
const OFF_LIST_ENUM_INT: i64 = 87435468;

fn enum_as_int(value: &EnumValue) -> i64 {
    value.as_int().unwrap_or(OFF_LIST_ENUM_INT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{Domain, DomainFit, Tempo, ValueRange};

    fn op(to: DataType, kind: Option<KindConversion>) -> OpConvert {
        OpConvert {
            label: None,
            input: UntypedInputPin {
                from: Operand::Parameter(0),
            },
            to,
            kind,
            alpha: None,
            domain: None,
        }
    }

    fn canonical(value: Value, to: DataType) -> Result<Value> {
        let kind = canonical_kind_conversion(&DataType::of_value(&value), &to);
        op(to, Some(kind)).converted(&value)
    }

    fn number(value: &Value) -> f64 {
        number_of(value).unwrap()
    }

    #[test]
    fn image_size_to_vec2() {
        let value = Value::ImageSize(ImageSizeValue(ImageSize::new(1920, 1080).unwrap()));
        assert_eq!(
            canonical(value, DataType::VECTOR2).unwrap(),
            Value::Vector2(Vector2Value(glam::DVec2::new(1920.0, 1080.0)))
        );
    }

    #[test]
    fn unsupported_pair_errors() {
        let value = Value::Path(PathValue::new("a/b.png"));
        assert!(canonical(value, DataType::IMAGE).is_err());
        assert!(!is_convertible(&DataType::PATH, &DataType::NUMBER));
    }

    #[test]
    fn bool_converts_to_int_zero_or_one() {
        let to_int = |bool| canonical(Value::Bool(BoolValue(bool)), DataType::INTEGER).unwrap();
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
            canonical(Value::Enum(off_list), DataType::INTEGER).unwrap(),
            Value::Integer(IntegerValue(OFF_LIST_ENUM_INT))
        );
    }

    /// A subtype two steps up still converts: an integer read as a grey.
    #[test]
    fn a_subtype_converts_through_every_step() {
        assert!(is_convertible(&DataType::INTEGER, &DataType::COLOR));
        assert_eq!(
            canonical(Value::Integer(IntegerValue(1)), DataType::COLOR).unwrap(),
            Value::Color(ColorValue::new(1., 1., 1., 1.))
        );
    }

    #[test]
    fn rounds_each_way_keeping_the_sign() {
        let to_int = |value: f64, rounding| {
            op(
                DataType::INTEGER,
                Some(KindConversion::NumberToInteger(rounding)),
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

    #[test]
    fn a_normalized_remaps_onto_its_wire_s_range() {
        let remap = op(
            DataType::NUMBER,
            Some(KindConversion::NormalizedToNumber(
                NormalizedToNumber::Remap(ValueRange { min: 2., max: 5. }),
            )),
        );
        assert_eq!(
            remap
                .converted(&Value::Normalized(NormalizedValue(0.)))
                .unwrap(),
            Value::Number(NumberValue(2.))
        );
        assert_eq!(
            remap
                .converted(&Value::Normalized(NormalizedValue(1.)))
                .unwrap(),
            Value::Number(NumberValue(5.))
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
        let tonemap = op(
            DataType::SDR_COLOR,
            Some(KindConversion::ColorToSdrColor(ColorToSdrColor::Tonemap)),
        );
        let Value::SdrColor(SdrColorValue(color)) = tonemap
            .converted(&Value::Color(ColorValue::new(4., 0., 0., 0.5)))
            .unwrap()
        else {
            panic!("an SDR colour")
        };
        assert!(color.r > 0. && color.r <= 1.);
        assert_eq!(color.a, 0.5, "its alpha untouched");
    }

    #[test]
    fn a_duration_reads_in_minutes_and_beats() {
        let in_unit = |unit| {
            number(
                &op(
                    DataType::NUMBER,
                    Some(KindConversion::DurationToNumber(unit)),
                )
                .converted(&Value::Duration(DurationValue::from_seconds_f64(90.)))
                .unwrap(),
            )
        };
        assert_eq!(in_unit(TimeUnit::Minutes), 1.5);
        assert_eq!(in_unit(TimeUnit::Beats(Tempo(120.))), 180.);
        assert_eq!(in_unit(TimeUnit::Milliseconds), 90_000.);
    }

    /// An image size is never 0, even rounded down from a collapsed layout.
    #[test]
    fn a_size_rounds_into_an_image_size_never_zero() {
        let size = |width, height, rounding| {
            op(
                DataType::IMAGE_SIZE,
                Some(KindConversion::Size2DToImageSize(rounding)),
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

    /// The parts apply in order: the alpha removed before the colour is
    /// read, the domain fitted after.
    #[test]
    fn a_colour_with_alpha_is_composited_read_and_clamped() {
        let mut luminance = op(
            DataType::NORMALIZED,
            Some(KindConversion::ColorToNumber(ColorToNumber::Luminance)),
        );
        luminance.alpha = Some(AlphaRemoval::default());
        luminance.domain = Some(FitToDomain {
            fit: DomainFit::Clamp,
            domain: Domain::UNIT,
        });
        let transparent_white = Value::Color(ColorValue::new(5., 5., 5., 0.));
        assert_eq!(
            luminance.converted(&transparent_white).unwrap(),
            Value::Normalized(NormalizedValue(0.)),
            "over black"
        );
        let opaque_bright = Value::Color(ColorValue::new(5., 5., 5., 1.));
        assert_eq!(
            luminance.converted(&opaque_bright).unwrap(),
            Value::Normalized(NormalizedValue(1.)),
            "clamped"
        );
    }
}
