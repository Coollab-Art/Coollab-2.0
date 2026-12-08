//! A cell's text and the value it holds, each way: what an authored table, a Table's reference
//! CSV and the Inspector's widgets read and write, so they agree on what a cell holds.

use runtime::operations::{bool_cell_text, float_cell_layout, parse_bool_cell, parse_float_cell};
use slots::prelude::{
    BoolValue, ColorValue, EnumOption, EnumValue, IntegerValue, TextValue, Value,
};
use slots::{ColorSpace, Encoding, LeafType, ValueType};
use utils::{Clamped, OptionExt, Result, ResultExt, internal_error, unsupported_error};

/// `value` as a cell of a column stored as `encoding` holds it: a number as Rust prints it,
/// shortest first, a vector's components separated by spaces, an option by its number
/// (`EnumOption::as_int`), a truth value `true` or `false`. A colour is held as its value holds
/// it (`ColorValue::ENCODING`, sRGB, straight), so only a column of that space and alpha holds
/// one: its channels clamped into [0, 1] for a column holding that range only, without its alpha
/// for an opaque column.
pub fn cell_text(value: &Value, encoding: &Encoding) -> Result<String> {
    let joined = |components: &[f64]| {
        (components.iter())
            .map(f64::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    };
    Ok(match value {
        value if let Some(components) = value.float_components() => joined(components),
        Value::Integer(integer) => integer.0.to_string(),
        Value::Enum(option) => option
            .as_int()
            .internal_context("an option set by its label alone")?
            .to_string(),
        Value::Bool(bool) => bool_cell_text(bool.0).to_owned(),
        Value::Text(text) => text.0.clone(),
        // In seconds, as a person reads a reference CSV.
        Value::Duration(duration) => duration.in_seconds_f64().to_string(),
        Value::Color(color) => {
            let is_srgb_straight = encoding.color_space().map(ColorSpace::id)
                == ColorValue::ENCODING.color_space().map(ColorSpace::id)
                && (encoding.alpha() == ColorValue::ENCODING.alpha() || !encoding.has_alpha());
            let (count, range) = (float_cell_layout(encoding).filter(|_| is_srgb_straight))
                .with_internal_context(|| {
                    format!("a colour cell of a column stored as {encoding:?}, not sRGB, straight")
                })?;
            let channels = (color.channels().into_iter())
                .map(f64::from)
                .map(|channel| match &range {
                    Some(range) => channel.clamped(*range.start(), *range.end()),
                    None => channel,
                })
                .take(count)
                .collect::<Vec<_>>();
            joined(&channels)
        }
        value => {
            return Err(unsupported_error!(
                "a Table's cell holding a {}",
                value.variant_name()
            ));
        }
    })
}

/// The value the cell `text` of a column of `leaf` holds, an Enum's one of `options` by its
/// number: a colour as its value holds it (`ColorValue::ENCODING`), from the column's sRGB,
/// straight, in [0, 1]. A user error on text that is no value of the column.
pub fn cell_value(text: &str, leaf: &LeafType, options: &[EnumOption]) -> Result<Value> {
    let encoding = leaf.column_storage()?.encoding();
    let value_type = *leaf.value_type();
    match encoding {
        Encoding::Bool => return Ok(Value::Bool(BoolValue(parse_bool_cell(text)?))),
        Encoding::Text => return Ok(Value::Text(TextValue(text.to_owned()))),
        Encoding::Integer => {
            let integer = (text.trim().parse::<i64>())
                .with_context(|| format!("`{text}` is not a whole number"))
                .fix("write a whole number in that cell")?;
            return Ok(match value_type {
                ValueType::Enum => Value::Enum(EnumValue::from_int(integer, options)),
                _ => Value::Integer(IntegerValue(integer)),
            });
        }
        _ => {}
    }
    if float_cell_layout(&encoding).is_none() {
        return Err(unsupported_error!("a Table's cell stored as {encoding:?}"));
    }
    let parts: Vec<&str> = text.split_whitespace().collect();
    let mut floats = Vec::new();
    parse_float_cell(&encoding, &parts, &mut floats)?;
    if value_type == ValueType::Color {
        // The column's sRGB, straight, in [0, 1] - what a colour value holds, in a wider range.
        let channel =
            |index: usize, absent: f64| floats.get(index).copied().unwrap_or(absent) as f32;
        return Ok(Value::Color(ColorValue::new(
            channel(0, 0.0),
            channel(1, 0.0),
            channel(2, 0.0),
            channel(3, 1.0),
        )));
    }
    let mut value = Value::default_of_value_type(value_type)
        .with_internal_context(|| format!("a {} has no default value", value_type.label()))?;
    let components = (value.float_components_mut())
        .with_internal_context(|| format!("a {}'s cell read as numbers", value_type.label()))?;
    if components.len() != floats.len() {
        return Err(internal_error!(
            "a {} of {} numbers, read from a cell of {}",
            value_type.label(),
            components.len(),
            floats.len()
        ));
    }
    components.copy_from_slice(&floats);
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::prelude::{NumberValue, Vector2Value};

    /// What a cell holds reads back as the value it was written from.
    #[test]
    fn a_value_written_to_a_cell_reads_back() {
        let options = slots::Interpolation::options_of(ValueType::Color);
        let leaves_and_values = [
            (
                LeafType::single(ValueType::Number),
                Value::Number(NumberValue(0.1)),
            ),
            (
                LeafType::single(ValueType::Vector2),
                Value::Vector2(Vector2Value([0.5, -2.0].into())),
            ),
            (
                LeafType::single(ValueType::Color).with_alpha_if(true),
                Value::Color(ColorValue::new(0.2, 0.4, 0.6, 0.5)),
            ),
            (
                LeafType::single(ValueType::Enum),
                Value::Enum(EnumValue::from_option(&options[1])),
            ),
        ];
        for (leaf, value) in leaves_and_values {
            let text = cell_text(&value, &leaf.column_storage().unwrap().encoding()).unwrap();
            assert_eq!(cell_value(&text, &leaf, &options).unwrap(), value, "{text}");
        }
    }

    /// A colour value may overshoot (`ColorValue::ENCODING`); a column holds [0, 1] only.
    #[test]
    fn a_colour_past_its_range_is_clamped_into_a_cell() {
        let leaf = LeafType::single(ValueType::Color).with_alpha_if(true);
        let text = cell_text(
            &Value::Color(ColorValue::new(1.5, -0.5, 0.5, 1.0)),
            &leaf.column_storage().unwrap().encoding(),
        )
        .unwrap();
        assert_eq!(
            cell_value(&text, &leaf, &[]).unwrap(),
            Value::Color(ColorValue::new(1.0, 0.0, 0.5, 1.0))
        );
    }

    /// A colour value is sRGB, straight: written into a column of linear light, it would be read
    /// as another colour.
    #[test]
    fn a_colour_is_not_written_into_a_cell_of_another_space() {
        let linear = Encoding::linear_color(slots::AlphaEncoding::Straight);
        assert!(cell_text(&Value::Color(ColorValue::BLACK), &linear).is_err());
    }

    #[test]
    fn a_cell_of_no_value_of_its_column_is_refused() {
        let number = LeafType::single(ValueType::Number);
        assert!(cell_value("one", &number, &[]).is_err());
        assert!(cell_value("1 2", &number, &[]).is_err());
        let colour = LeafType::single(ValueType::Color).with_alpha_if(true);
        assert!(cell_value("2 0 0 1", &colour, &[]).is_err());
    }
}
