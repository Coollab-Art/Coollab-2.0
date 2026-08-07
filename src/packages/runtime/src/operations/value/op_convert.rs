use crate::prelude::*;
use values::prelude::*;

/// Converts a value pin from one data type to another (e.g. `ImageSize` -> `Vec2`
/// so a float uniform can read an integer size). The target type is fixed config;
/// `convert_value` is the single source of truth for which conversions exist.
/// A cached operation despite being cheap - see why in `97-ImageSize Value and
/// Conversions.md` and `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone)]
pub struct OpConvertDesc {
    pub label: Option<String>,
    pub input: OutputPinRef,
    pub to: DataType,
}

impl OpConvertDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.input]
    }
}

/// The runtime op has no state beyond its desc, so it *is* the desc. See
/// `91-IrNode Unification.md`.
pub type OpConvert = OpConvertDesc;

impl Operation for OpConvertDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Convert")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let value = ctx.resolve_value(self.input)?;
        Ok(vec![Data::Value(convert_value(&value, self.to)?)])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

/// Converts a CPU value to another data type, erroring on an unsupported pair.
/// The single source of truth for value conversions; keep `is_convertible` in sync.
pub fn convert_value(value: &Value, to: DataType) -> Result<Value> {
    match (value, to) {
        (Value::ImageSize(size), DataType::Vec2) => Ok(Value::Vec2(Vec2Value(glam::Vec2::new(
            size.0.width as f32,
            size.0.height as f32,
        )))),
        (Value::ImageSize(size), DataType::IVec2) => Ok(Value::IVec2(IVec2Value(
            glam::IVec2::new(size.0.width as i32, size.0.height as i32),
        ))),
        (Value::Int(value), DataType::Float) => Ok(Value::Float(FloatValue(value.0 as f32))),
        (Value::Uint(value), DataType::Float) => Ok(Value::Float(FloatValue(value.0 as f32))),
        (Value::Bool(value), DataType::Float) => {
            Ok(Value::Float(FloatValue(if value.0 { 1. } else { 0. })))
        }
        (Value::Bool(value), DataType::Uint) => {
            Ok(Value::Uint(UintValue(if value.0 { 1 } else { 0 })))
        }
        (Value::Bool(value), DataType::Int) => {
            Ok(Value::Int(IntValue(if value.0 { 1 } else { 0 })))
        }
        (Value::Event(value), DataType::Uint) => Ok(Value::Uint(UintValue(if value.triggered() {
            1
        } else {
            0
        }))),
        (Value::Event(value), DataType::Int) => {
            Ok(Value::Int(IntValue(if value.triggered() { 1 } else { 0 })))
        }
        (Value::Enum(value), DataType::Int) => Ok(Value::Int(IntValue(enum_as_int(value)))),
        (Value::Enum(value), DataType::Float) => {
            Ok(Value::Float(FloatValue(enum_as_int(value) as f32)))
        }
        (Value::FrameIndex(value), DataType::Int) => Ok(Value::Int(IntValue(value.frame_index()))),
        (Value::FrameIndex(value), DataType::Uint) => {
            Ok(Value::Uint(UintValue(value.frame_index() as u32)))
        }
        // TODO(Convert) graduates to a dedicated node carrying a colorspace
        // config when one is needed. See `120-Convert Redesign.md`.
        (Value::Color(value), DataType::Vec4) => Ok(Value::Vec4(Vec4Value(glam::Vec4::new(
            value.r, value.g, value.b, value.a,
        )))),
        // TODO(Convert) graduates to a dedicated node carrying a component
        // config when one is needed. See `120-Convert Redesign.md`.
        (Value::Date(value), DataType::Vec4) => Ok(Value::Vec4(Vec4Value(value.0))),
        (value, to) => Err(format!(
            "no conversion from a {:?} value to {to:?}",
            DataType::of_value(value)
        )
        .into()),
    }
}

/// The fallback sentinel is chosen to miss common valid enum ints (0, -1).
/// TODO(Convert) the guessed sentinel wants a representation rethink (an explicit
/// off-list signal, not a magic int) - likely a dedicated `DtnConvert*` node when
/// that lands. See `120-Convert Redesign.md`. Also in the case of ISF we want a
/// fallback int to match the spec, but probably in other cases this should just
/// be an Error
fn enum_as_int(value: &EnumValue) -> i32 {
    value.as_int().unwrap_or(87435468)
}

/// Whether `convert_value` supports `from -> to`. Lets the compiler reject an
/// impossible conversion at codegen time rather than at frame time. Keep in sync
/// with `convert_value`.
pub fn is_convertible(from: DataType, to: DataType) -> bool {
    matches!(
        (from, to),
        (DataType::ImageSize, DataType::Vec2)
            | (DataType::ImageSize, DataType::IVec2)
            | (DataType::Int, DataType::Float)
            | (DataType::Uint, DataType::Float)
            | (DataType::Bool, DataType::Float)
            | (DataType::Bool, DataType::Uint)
            | (DataType::Bool, DataType::Int)
            | (DataType::Event, DataType::Uint)
            | (DataType::Event, DataType::Int)
            | (DataType::Enum, DataType::Int)
            | (DataType::Enum, DataType::Float)
            | (DataType::FrameIndex, DataType::Int)
            | (DataType::FrameIndex, DataType::Uint)
            | (DataType::Color, DataType::Vec4)
            | (DataType::Date, DataType::Vec4)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use utils::ImageSize;

    #[test]
    fn image_size_to_vec2() {
        let value = Value::ImageSize(ImageSizeValue(ImageSize {
            width: 1920,
            height: 1080,
        }));
        let Value::Vec2(Vec2Value(vec2)) = convert_value(&value, DataType::Vec2).unwrap() else {
            panic!("expected a Vec2");
        };
        assert_eq!(vec2, glam::Vec2::new(1920.0, 1080.0));
    }

    #[test]
    fn unsupported_pair_errors() {
        let value = Value::Path(PathValue::new("a/b.png"));
        assert!(convert_value(&value, DataType::Image).is_err());
    }

    #[test]
    fn bool_converts_to_uint_zero_or_one() {
        let Value::Uint(UintValue(one)) =
            convert_value(&Value::Bool(BoolValue(true)), DataType::Uint).unwrap()
        else {
            panic!("expected a Uint");
        };
        let Value::Uint(UintValue(zero)) =
            convert_value(&Value::Bool(BoolValue(false)), DataType::Uint).unwrap()
        else {
            panic!("expected a Uint");
        };
        assert_eq!((one, zero), (1, 0));
    }

    #[test]
    fn bool_converts_to_int_zero_or_one() {
        let Value::Int(IntValue(one)) =
            convert_value(&Value::Bool(BoolValue(true)), DataType::Int).unwrap()
        else {
            panic!("expected an Int");
        };
        let Value::Int(IntValue(zero)) =
            convert_value(&Value::Bool(BoolValue(false)), DataType::Int).unwrap()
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
            convert_value(&Value::Enum(off_list), DataType::Int).unwrap()
        else {
            panic!("expected an Int");
        };
        assert_eq!(as_int, 87435468);
    }
}
