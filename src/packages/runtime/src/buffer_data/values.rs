//! A column's elements as the values a single slot holds, and back: what a
//! body called once per row reads of its row, and what its outputs are
//! gathered into (`OpForEachRow`).

use super::{
    BoolByte, BufferContent, BufferData, BufferElement, OpaqueSrgbF64, StraightSrgbF64,
    TextColumn,
};
use crate::prelude::*;
use std::ops::Range;
use slots::TimeEncodingUnit;
use slots::prelude::{
    AngleValue, BoolValue, ColorValue, DurationValue, IntegerValue, NumberValue, OpacityValue,
    PercentageValue, Rotation2DValue, TextValue, Value, Vector2Value, Vector3Value, Vector4Value,
};

impl BufferData {
    /// Its element at `index`, as the value a single slot of its ValueType holds. Errs on an
    /// index past its end, or a description no value is read from yet. Reading many,
    /// [`Self::element_values`] resolves how once.
    pub fn element_value(&self, index: usize) -> Result<Value> {
        self.values_in(index..index + 1)?
            .pop()
            .with_internal_context(|| self.past_its_end(index))
    }

    /// Each of its elements, as [`Self::element_value`] reads one.
    pub fn element_values(&self) -> Result<Vec<Value>> {
        self.values_in(0..self.capacity())
    }

    /// Its elements at `rows`, how to read them resolved once for all of them.
    fn values_in(&self, rows: Range<usize>) -> Result<Vec<Value>> {
        if let BufferContent::Text(texts) = &self.content {
            return (rows.clone())
                .map(|index| {
                    let text = texts
                        .get(index)
                        .with_internal_context(|| self.past_its_end(index))?;
                    Ok(Value::Text(TextValue(text.to_owned())))
                })
                .collect();
        }
        let stored = self.stored()?;
        let srgb = |[r, g, b, a]: [f64; 4]| {
            Value::Color(ColorValue::new(r as f32, g as f32, b as f32, a as f32))
        };
        let seconds = TimeEncodingUnit::Seconds;
        if stored == Stored::SRGB_F64_OPAQUE {
            return self.each(rows, |OpaqueSrgbF64([r, g, b])| Ok(srgb([r, g, b, 1.0])));
        }
        if stored == Stored::SRGB_F64_STRAIGHT {
            return self.each(rows, |StraightSrgbF64(rgba)| Ok(srgb(rgba)));
        }
        match (stored.encoding(), stored.format()) {
            (Encoding::Number, Format::F64) => {
                self.each(rows, |number: f64| Ok(Value::Number(NumberValue(number))))
            }
            (Encoding::Number, Format::F32) => self.each(rows, |number: f32| {
                Ok(Value::Number(NumberValue(number.into())))
            }),
            (Encoding::Integer, Format::I64) => {
                self.each(rows, |integer: i64| Ok(Value::Integer(IntegerValue(integer))))
            }
            (Encoding::Integer, Format::I32) => self.each(rows, |integer: i32| {
                Ok(Value::Integer(IntegerValue(integer.into())))
            }),
            (Encoding::Integer, Format::U32) => self.each(rows, |integer: u32| {
                Ok(Value::Integer(IntegerValue(integer.into())))
            }),
            (Encoding::Bool, Format::U8) => {
                self.each(rows, |bool: BoolByte| Ok(Value::Bool(BoolValue(bool.get()))))
            }
            (Encoding::Vector2, Format::F64) => self.each(rows, |vector: [f64; 2]| {
                Ok(Value::Vector2(Vector2Value(vector.into())))
            }),
            (Encoding::Vector3, Format::F64) => self.each(rows, |vector: [f64; 3]| {
                Ok(Value::Vector3(Vector3Value(vector.into())))
            }),
            (Encoding::Vector4, Format::F64) => self.each(rows, |vector: [f64; 4]| {
                Ok(Value::Vector4(Vector4Value(vector.into())))
            }),
            // What a shader's array holds, read back.
            (Encoding::Vector2, Format::F32) => self.each(rows, |vector: [f32; 2]| {
                Ok(Value::Vector2(Vector2Value(vector.map(f64::from).into())))
            }),
            (Encoding::Vector4, Format::F32) => self.each(rows, |vector: [f32; 4]| {
                Ok(Value::Vector4(Vector4Value(vector.map(f64::from).into())))
            }),
            // Each read back as the value of its ValueType holds it.
            (Encoding::Percentage, Format::F32) => self.each(rows, |value: f32| {
                Ok(Value::Percentage(PercentageValue(value.into())))
            }),
            (Encoding::Opacity, Format::F32) => self.each(rows, |value: f32| {
                Ok(Value::Opacity(OpacityValue(value.into())))
            }),
            (Encoding::Duration { unit }, Format::F32) if unit == seconds => {
                self.each(rows, |seconds: f32| {
                    Ok(Value::Duration(DurationValue::from_seconds_f64(
                        seconds.into(),
                    )))
                })
            }
            // In the unit or the transfer and alpha a value of its ValueType holds.
            (Encoding::Angle { .. }, Format::F32) => {
                let conversion = in_cpu_value_encoding(&stored)?;
                self.each(rows, |angle: f32| {
                    Ok(Value::Angle(AngleValue(
                        conversion.applied_to(&[angle.into()])?[0],
                    )))
                })
            }
            (Encoding::Rotation2D { .. }, Format::F32) => {
                let conversion = in_cpu_value_encoding(&stored)?;
                self.each(rows, |angle: f32| {
                    Ok(Value::Rotation2D(Rotation2DValue(
                        conversion.applied_to(&[angle.into()])?[0],
                    )))
                })
            }
            (Encoding::Color { .. }, Format::F32) => {
                let conversion = in_cpu_value_encoding(&stored)?;
                self.each(rows, |channels: [f32; 4]| {
                    let [r, g, b, a] = conversion.applied_to_channels(channels)?;
                    Ok(Value::Color(ColorValue::new(r, g, b, a)))
                })
            }
            _ => Err(unsupported_error!(
                "reading a column stored as {stored:?} one row at a time"
            )),
        }
    }

    /// `read` of each of its elements at `rows`, laid out as `T`.
    fn each<T: BufferElement + Copy>(
        &self,
        rows: Range<usize>,
        read: impl Fn(T) -> Result<Value>,
    ) -> Result<Vec<Value>> {
        let elements = self.elements::<T>()?;
        (rows.clone())
            .map(|index| {
                let element = elements
                    .get(index)
                    .with_internal_context(|| self.past_its_end(index))?;
                read(*element)
            })
            .collect()
    }

    /// A column of `values`, each held as `held`, a Table's column's
    /// (`LeafType::column_storage`). Errs on a value of another ValueType than
    /// `held` holds: our bug, a column being typed by the slot whose
    /// values fill it.
    pub fn from_values(key: Key, held: Held, values: &[Value]) -> Result<Self> {
        let other = |value: &Value| {
            internal_error!(
                "a {} is gathered into a column of {held:?}",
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
        Ok(match held {
            Held::Stored(Stored::NUMBER_F64) => {
                column!(Value::Number(NumberValue(number)) => *number)
            }
            Held::Stored(Stored::INTEGER_I64) => {
                column!(Value::Integer(IntegerValue(integer)) => *integer)
            }
            Held::Stored(Stored::BOOL_U8) => {
                column!(Value::Bool(BoolValue(value)) => BoolByte::from(*value))
            }
            Held::Value(Encoding::Text) => {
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
            Held::Stored(Stored::VECTOR2_F64) => {
                column!(Value::Vector2(Vector2Value(vector)) => vector.to_array())
            }
            Held::Stored(Stored::VECTOR3_F64) => {
                column!(Value::Vector3(Vector3Value(vector)) => vector.to_array())
            }
            Held::Stored(Stored::VECTOR4_F64) => {
                column!(Value::Vector4(Vector4Value(vector)) => vector.to_array())
            }
            Held::Stored(Stored::SRGB_F64_OPAQUE) => column!(Value::Color(color) => OpaqueSrgbF64([
                color.r.into(),
                color.g.into(),
                color.b.into(),
            ])),
            Held::Stored(Stored::SRGB_F64_STRAIGHT) => {
                column!(Value::Color(color) => StraightSrgbF64([
                    color.r.into(),
                    color.g.into(),
                    color.b.into(),
                    color.a.into(),
                ]))
            }
            held => {
                return Err(internal_error!(
                    "values are gathered into a column of {held:?}, which no Table holds"
                ));
            }
        })
    }

    /// Its element at `index`, of the type it is laid out as.
    fn past_its_end(&self, index: usize) -> String {
        format!("element {index} of a column of {} is read", self.capacity())
    }
}

/// The conversion of an element stored as `stored` into the encoding a value of its ValueType
/// holds.
fn in_cpu_value_encoding(stored: &Stored) -> Result<EncodingConversion> {
    let value_type = stored.value_type();
    let held = Encoding::of_cpu_value(value_type)
        .with_internal_context(|| format!("no value holds a {value_type:?}"))?;
    EncodingConversion::between(&stored.encoding(), &held)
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
            let gathered = BufferData::from_values(Key::of(&9), column.held(), &values).unwrap();
            let read_again: Vec<Value> = (0..gathered.known_len().unwrap())
                .map(|index| gathered.element_value(index).unwrap())
                .collect();
            assert_eq!(read_again, values, "{:?}", column.held());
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
            BufferData::from_values(Key::of(&0), Held::Stored(Stored::NUMBER_F64), &values)
                .is_err()
        );
    }
}
