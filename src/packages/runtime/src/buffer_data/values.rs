//! A column's elements as the values a single slot holds, and back: what a
//! body called once per row reads of its row, and what its outputs are
//! gathered into (`OpForEachRow`).

use super::{BoolByte, BufferData, BufferElement, OpaqueSrgbF64, StraightSrgbF64, TextColumn};
use crate::prelude::*;
use slots::prelude::{
    AngleValue, BoolValue, ColorValue, DurationValue, IntegerValue, NumberValue, OpacityValue, PercentageValue,
    Rotation2DValue, TextValue, Value, Vector2Value, Vector3Value, Vector4Value,
};
use slots::{BoolWidth, IntWidth, TimeEncoding};

impl BufferData {
    /// Its element at `index`, as the value a single slot of its ValueType holds.
    /// Errs on an index past its end, or an encoding no value is read from
    /// yet.
    pub fn element_value(&self, index: usize) -> Result<Value> {
        let srgb = |[r, g, b, a]: [f64; 4]| {
            Value::Color(ColorValue::new(r as f32, g as f32, b as f32, a as f32))
        };
        Ok(match self.encoding {
            Encoding::Number(FloatWidth::F64) => Value::Number(NumberValue(self.at(index)?)),
            Encoding::Number(FloatWidth::F32) => {
                Value::Number(NumberValue(self.at::<f32>(index)?.into()))
            }
            Encoding::Integer(IntWidth::I64) => Value::Integer(IntegerValue(self.at(index)?)),
            Encoding::Integer(IntWidth::I32) => {
                Value::Integer(IntegerValue(self.at::<i32>(index)?.into()))
            }
            Encoding::Integer(IntWidth::U32) => {
                Value::Integer(IntegerValue(self.at::<u32>(index)?.into()))
            }
            Encoding::Bool(BoolWidth::Native) => {
                Value::Bool(BoolValue(self.at::<BoolByte>(index)?.get()))
            }
            Encoding::Text => Value::Text(TextValue(
                self.texts()?
                    .get(index)
                    .with_internal_context(|| self.past_its_end(index))?
                    .to_owned(),
            )),
            Encoding::Vector2(FloatWidth::F64) => {
                Value::Vector2(Vector2Value(self.at::<[f64; 2]>(index)?.into()))
            }
            Encoding::Vector3(FloatWidth::F64) => {
                Value::Vector3(Vector3Value(self.at::<[f64; 3]>(index)?.into()))
            }
            Encoding::Vector4(FloatWidth::F64) => {
                Value::Vector4(Vector4Value(self.at::<[f64; 4]>(index)?.into()))
            }
            // What a shader's array holds, read back.
            Encoding::Vector2(FloatWidth::F32) => Value::Vector2(Vector2Value(
                self.at::<[f32; 2]>(index)?.map(f64::from).into(),
            )),
            Encoding::Vector4(FloatWidth::F32) => Value::Vector4(Vector4Value(
                self.at::<[f32; 4]>(index)?.map(f64::from).into(),
            )),
            Encoding::SRGB_F64_OPAQUE => {
                let OpaqueSrgbF64([r, g, b]) = self.at(index)?;
                srgb([r, g, b, 1.0])
            }
            Encoding::SRGB_F64_STRAIGHT => {
                let StraightSrgbF64(rgba) = self.at(index)?;
                srgb(rgba)
            }
            // Each read back as the value of its ValueType holds it.
            Encoding::Percentage(ChannelWidth::F32) => {
                Value::Percentage(PercentageValue(self.at::<f32>(index)?.into()))
            }
            Encoding::Opacity(ChannelWidth::F32) => {
                Value::Opacity(OpacityValue(self.at::<f32>(index)?.into()))
            }
            Encoding::Duration(TimeEncoding::Seconds(FloatWidth::F32)) => Value::Duration(
                DurationValue::from_seconds_f64(self.at::<f32>(index)?.into()),
            ),
            // In the unit or the space and alpha a value of its ValueType holds.
            Encoding::Angle {
                width: FloatWidth::F32,
                ..
            } => Value::Angle(AngleValue(
                self.as_a_value_holds(&[self.at::<f32>(index)?.into()])?[0],
            )),
            Encoding::Rotation2D {
                width: FloatWidth::F32,
                ..
            } => Value::Rotation2D(Rotation2DValue(
                self.as_a_value_holds(&[self.at::<f32>(index)?.into()])?[0],
            )),
            Encoding::Color {
                storage:
                    ColorStorage::Float {
                        width: FloatWidth::F32,
                        ..
                    },
                ..
            } => {
                let [r, g, b, a] = self
                    .as_a_value_holds(&self.at::<[f32; 4]>(index)?.map(f64::from))?
                    .map(|channel| channel as f32);
                Value::Color(ColorValue::new(r, g, b, a))
            }
            encoding => {
                return Err(unsupported_error!(
                    "reading a column stored as {encoding:?} one row at a time"
                ));
            }
        })
    }

    /// `components`, of an element of its encoding, in the encoding a value
    /// of its ValueType holds.
    fn as_a_value_holds(&self, components: &[f64]) -> Result<[f64; 4]> {
        let value_type = self.encoding.value_type();
        let held = Encoding::of_cpu_value(value_type)
            .with_internal_context(|| format!("no value holds a {value_type:?}"))?;
        EncodingConversion::between(&self.encoding, &held)?.applied_to(components)
    }

    /// A column of `values`, each stored as `encoding`, a Table's column's
    /// (`LeafType::column_encoding`). Errs on a value of another ValueType than
    /// `encoding` stores: our bug, a column being typed by the slot whose
    /// values fill it.
    pub fn from_values(key: Key, encoding: Encoding, values: &[Value]) -> Result<Self> {
        let other = |value: &Value| {
            internal_error!(
                "a {} is gathered into a column of {encoding:?}",
                DataType::of_value(value)
            )
        };
        fn each<'a, T>(
            values: &'a [Value],
            read: impl Fn(&'a Value) -> Option<T>,
            other: impl Fn(&Value) -> Error,
        ) -> Result<Vec<T>> {
            values
                .iter()
                .map(|value| read(value).ok_or_else(|| other(value)))
                .collect()
        }
        // A column of `$element`, made of each value matching `$pattern`.
        macro_rules! column {
            ($pattern:pat => $element:expr) => {
                BufferData::from_cpu(
                    key,
                    each(
                        values,
                        |value| match value {
                            $pattern => Some($element),
                            _ => None,
                        },
                        other,
                    )?,
                )
            };
        }
        Ok(match encoding {
            Encoding::Number(FloatWidth::F64) => {
                column!(Value::Number(NumberValue(number)) => *number)
            }
            Encoding::Integer(IntWidth::I64) => {
                column!(Value::Integer(IntegerValue(integer)) => *integer)
            }
            Encoding::Bool(BoolWidth::Native) => {
                column!(Value::Bool(BoolValue(value)) => BoolByte::from(*value))
            }
            Encoding::Text => {
                let texts = each(
                    values,
                    |value| match value {
                        Value::Text(TextValue(text)) => Some(text.as_str()),
                        _ => None,
                    },
                    other,
                )?;
                BufferData::from_texts(key, texts.into_iter().collect::<TextColumn>())
            }
            Encoding::Vector2(FloatWidth::F64) => {
                column!(Value::Vector2(Vector2Value(vector)) => vector.to_array())
            }
            Encoding::Vector3(FloatWidth::F64) => {
                column!(Value::Vector3(Vector3Value(vector)) => vector.to_array())
            }
            Encoding::Vector4(FloatWidth::F64) => {
                column!(Value::Vector4(Vector4Value(vector)) => vector.to_array())
            }
            Encoding::SRGB_F64_OPAQUE => column!(Value::Color(color) => OpaqueSrgbF64([
                color.r.into(),
                color.g.into(),
                color.b.into(),
            ])),
            Encoding::SRGB_F64_STRAIGHT => column!(Value::Color(color) => StraightSrgbF64([
                color.r.into(),
                color.g.into(),
                color.b.into(),
                color.a.into(),
            ])),
            encoding => {
                return Err(internal_error!(
                    "values are gathered into a column of {encoding:?}, which no Table holds"
                ));
            }
        })
    }

    /// Its element at `index`, of the type its encoding is stored as.
    fn at<T: BufferElement + Copy>(&self, index: usize) -> Result<T> {
        self.elements::<T>()?
            .get(index)
            .copied()
            .with_internal_context(|| self.past_its_end(index))
    }

    fn past_its_end(&self, index: usize) -> String {
        format!("element {index} of a column of {} is read", self.capacity())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a row reads gathers back into the same column, for each ValueType a
    /// Table's column holds.
    #[test]
    fn values_read_from_a_column_gather_back_into_it() {
        let columns = [
            BufferData::from_cpu(Key::of(&0), vec![0.5f64, -2.0]),
            BufferData::from_cpu(Key::of(&1), vec![3i64, -4]),
            BufferData::from_texts(Key::of(&2), ["sun", ""].into_iter().collect()),
            BufferData::from_cpu(Key::of(&3), vec![[1.0f64, 2.0], [3.0, 4.0]]),
            BufferData::from_cpu(Key::of(&4), vec![OpaqueSrgbF64([0.5, 0.25, 1.0])]),
            BufferData::from_cpu(
                Key::of(&5),
                vec![BoolByte::from(true), BoolByte::from(false)],
            ),
        ];
        for column in columns {
            let values: Vec<Value> = (0..column.known_len().unwrap())
                .map(|index| column.element_value(index).unwrap())
                .collect();
            let gathered =
                BufferData::from_values(Key::of(&9), column.encoding(), &values).unwrap();
            let read_again: Vec<Value> = (0..gathered.known_len().unwrap())
                .map(|index| gathered.element_value(index).unwrap())
                .collect();
            assert_eq!(read_again, values, "{:?}", column.encoding());
        }
    }

    #[test]
    fn an_element_past_the_end_is_an_error() {
        let column = BufferData::from_cpu(Key::of(&0), vec![1.0f64]);
        assert!(column.element_value(1).is_err());
    }

    #[test]
    fn a_value_of_another_kind_is_not_gathered() {
        let values = [Value::Integer(IntegerValue(1))];
        assert!(
            BufferData::from_values(Key::of(&0), Encoding::Number(FloatWidth::F64), &values)
                .is_err()
        );
    }
}
