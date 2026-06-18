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

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let value = ctx.resolve_value(self.input)?;
        Ok(Data::Value(convert_value(&value, self.to)?))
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
        (value, to) => Err(format!(
            "no conversion from a {:?} value to {to:?}",
            DataType::of_value(value)
        )
        .into()),
    }
}

/// Whether `convert_value` supports `from -> to`. Lets the compiler reject an
/// impossible conversion at lower time rather than at frame time. Keep in sync
/// with `convert_value`.
pub fn is_convertible(from: DataType, to: DataType) -> bool {
    matches!((from, to), (DataType::ImageSize, DataType::Vec2))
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
}
