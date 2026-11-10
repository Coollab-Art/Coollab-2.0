use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use values::prelude::*;

/// Converts a value pin from one data type to another (e.g. `ImageSize` -> `Vec2`
/// so a float uniform can read an integer size). The target type is fixed config.
/// See `97-ImageSize Value and Conversions.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvert {
    pub label: Option<String>,
    pub input: UntypedInputPin,
    pub to: DataType,
}

impl Execute for OpConvert {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let value = ctx.resolve_value(self.input.from)?;
        Ok(OpOutput::Ready(vec![Data::Value(convert_value(
            &value, &self.to,
        )?)]))
    }
}

impl OpTraits for OpConvert {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// Converts a CPU value to another data type, erroring on an unsupported pair.
pub fn convert_value(value: &Value, to: &DataType) -> Result<Value> {
    let from = DataType::of_value(value);
    conversion(&from, to)
        .and_then(|convert| convert(value))
        .with_internal_context(|| format!("no conversion from a {from:?} value to {to:?}"))
}

/// Whether `convert_value` supports `from -> to`. Lets the compiler reject an
/// impossible conversion at codegen time rather than at frame time.
pub fn is_convertible(from: &DataType, to: &DataType) -> bool {
    conversion(from, to).is_some()
}

/// `None` only for a value not of the type the conversion was looked up for.
type Conversion = fn(&Value) -> Option<Value>;

/// Every conversion there is: the one table `convert_value` and
/// `is_convertible` both read.
fn conversion(from: &DataType, to: &DataType) -> Option<Conversion> {
    let conversion: Conversion = match (from, to) {
        (DataType::ImageSize, DataType::Vec2) => |value| match value {
            Value::ImageSize(size) => Some(Value::Vec2(Vec2Value(glam::DVec2::new(
                size.0.width() as f64,
                size.0.height() as f64,
            )))),
            _ => None,
        },
        (DataType::ImageSize, DataType::IVec2) => |value| match value {
            Value::ImageSize(size) => Some(Value::IVec2(IVec2Value(glam::I64Vec2::new(
                size.0.width().into(),
                size.0.height().into(),
            )))),
            _ => None,
        },
        (DataType::Int, DataType::Float) => |value| match value {
            Value::Int(value) => Some(Value::Float(FloatValue(value.0 as f64))),
            _ => None,
        },
        (DataType::Bool, DataType::Float) => |value| match value {
            Value::Bool(value) => Some(Value::Float(FloatValue(if value.0 { 1. } else { 0. }))),
            _ => None,
        },
        (DataType::Bool, DataType::Int) => |value| match value {
            Value::Bool(value) => Some(Value::Int(IntValue(if value.0 { 1 } else { 0 }))),
            _ => None,
        },
        (DataType::Event, DataType::Int) => |value| match value {
            Value::Event(value) => {
                Some(Value::Int(IntValue(if value.triggered() { 1 } else { 0 })))
            }
            _ => None,
        },
        (DataType::Enum, DataType::Int) => |value| match value {
            Value::Enum(value) => Some(Value::Int(IntValue(enum_as_int(value)))),
            _ => None,
        },
        (DataType::Enum, DataType::Float) => |value| match value {
            Value::Enum(value) => Some(Value::Float(FloatValue(enum_as_int(value) as f64))),
            _ => None,
        },
        (DataType::FrameIndex, DataType::Int) => |value| match value {
            Value::FrameIndex(value) => Some(Value::Int(IntValue(value.frame_index()))),
            _ => None,
        },
        (DataType::IVec2, DataType::Vec2) => |value| match value {
            Value::IVec2(value) => Some(Value::Vec2(Vec2Value(value.0.as_dvec2()))),
            _ => None,
        },
        (DataType::IVec3, DataType::Vec3) => |value| match value {
            Value::IVec3(value) => Some(Value::Vec3(Vec3Value(value.0.as_dvec3()))),
            _ => None,
        },
        (DataType::IVec4, DataType::Vec4) => |value| match value {
            Value::IVec4(value) => Some(Value::Vec4(Vec4Value(value.0.as_dvec4()))),
            _ => None,
        },
        // TODO(Convert) graduates to a dedicated node carrying a colorspace
        // config when one is needed. See `120-Convert Redesign.md`.
        (DataType::Color, DataType::Vec4) => |value| match value {
            Value::Color(value) => Some(Value::Vec4(Vec4Value(glam::DVec4::new(
                value.r as f64,
                value.g as f64,
                value.b as f64,
                value.a as f64,
            )))),
            _ => None,
        },
        // TODO(Convert) graduates to a dedicated node carrying a component
        // config when one is needed. See `120-Convert Redesign.md`.
        (DataType::Date, DataType::Vec4) => |value| match value {
            Value::Date(value) => Some(Value::Vec4(Vec4Value(value.0))),
            _ => None,
        },
        _ => return None,
    };
    Some(conversion)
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
    use utils::ImageSize;

    #[test]
    fn image_size_to_vec2() {
        let value = Value::ImageSize(ImageSizeValue(ImageSize::new(1920, 1080).unwrap()));
        let Value::Vec2(Vec2Value(vec2)) = convert_value(&value, &DataType::Vec2).unwrap() else {
            panic!("expected a Vec2");
        };
        assert_eq!(vec2, glam::DVec2::new(1920.0, 1080.0));
    }

    #[test]
    fn unsupported_pair_errors() {
        let value = Value::Path(PathValue::new("a/b.png"));
        assert!(convert_value(&value, &DataType::Image).is_err());
    }

    #[test]
    fn bool_converts_to_int_zero_or_one() {
        let Value::Int(IntValue(one)) =
            convert_value(&Value::Bool(BoolValue(true)), &DataType::Int).unwrap()
        else {
            panic!("expected an Int");
        };
        let Value::Int(IntValue(zero)) =
            convert_value(&Value::Bool(BoolValue(false)), &DataType::Int).unwrap()
        else {
            panic!("expected an Int");
        };
        assert_eq!((one, zero), (1, 0));
    }

    /// An off-list enum (no `as_int`) converts to the sentinel that drives the
    /// shader's `else` branch, rather than erroring or defaulting to 0/-1.
    #[test]
    fn off_list_enum_converts_to_the_sentinel_int() {
        let off_list = EnumValue::label_only("not-a-real-option");
        assert!(off_list.as_int().is_none());
        let Value::Int(IntValue(as_int)) =
            convert_value(&Value::Enum(off_list), &DataType::Int).unwrap()
        else {
            panic!("expected an Int");
        };
        assert_eq!(as_int, OFF_LIST_ENUM_INT);
    }
}
