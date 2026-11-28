//! A Table a test's graph gave, as the CSV its reference holds: a column per
//! member, each cell spelled as a table authored in an app holds it - a
//! number as Rust prints it, shortest first, a vector's or a colour's
//! components separated by spaces, a truth value `true` or `false` - so a
//! reference reads as the table the user would see.

use crate::Result;
use runtime::operations::{bool_cell_text, csv_components};
use runtime::{BufferData, Data};
use slots::Encoding;
use slots::prelude::Value;
use table::CsvCells;
use utils::{internal_error, unsupported_error};

/// `outputs`, a Table's columns in the order of its members, headed by
/// `header`.
pub(super) fn table_csv(header: &[String], outputs: Vec<Data>) -> Result<String> {
    let columns = outputs
        .into_iter()
        .map(|output| match output {
            Data::Buffer(column) => Ok(column),
            other => Err(internal_error!(
                "a Table's column is a buffer, not {}",
                <&'static str>::from(&other)
            )),
        })
        .collect::<Result<Vec<BufferData>>>()?;
    if columns.len() != header.len() {
        return Err(internal_error!(
            "the graph gave {} columns, its output declares {}",
            columns.len(),
            header.len()
        ));
    }
    // A column counted on the GPU is read back first: a `DtnReadBack`, whose
    // option a `DtnMatchOption` opens.
    let lengths = columns
        .iter()
        .map(BufferData::known_len)
        .collect::<utils::Result<Vec<usize>>>()?;
    let row_count = lengths.first().copied().unwrap_or(0);
    if lengths.iter().any(|&length| length != row_count) {
        return Err(internal_error!(
            "the columns of the Table have different row counts"
        ));
    }
    let rows = (0..row_count)
        .map(|row| {
            columns
                .iter()
                .map(|column| cell_text(&column.element_value(row)?, &column.encoding()))
                .collect::<Result<Vec<String>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    CsvCells::new(header.to_vec(), rows).to_csv()
}

/// `value`, of a column stored as `encoding`, as an authored table's cell
/// holds it: an opaque colour's without its alpha.
fn cell_text(value: &Value, encoding: &Encoding) -> Result<String> {
    let joined = |components: &[f64]| {
        components
            .iter()
            .map(f64::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    };
    Ok(match value {
        value if let Some(components) = value.float_components() => joined(components),
        Value::Integer(integer) => integer.0.to_string(),
        Value::Bool(bool) => bool_cell_text(bool.0).to_owned(),
        Value::Text(text) => text.0.clone(),
        // In seconds, as a particle's age and lifetime are stored.
        Value::Duration(duration) => duration.in_seconds_f64().to_string(),
        Value::Color(color) => {
            let components = color.channels().map(f64::from);
            match csv_components(encoding) {
                Some(names) => joined(&components[..names.len()]),
                None => return Err(internal_error!("a colour column stored as {encoding:?}")),
            }
        }
        value => {
            return Err(unsupported_error!(
                "a Table's cell holding a {}",
                value.variant_name()
            ));
        }
    })
}
