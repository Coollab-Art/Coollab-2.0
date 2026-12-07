//! A Table a test's graph gave, as the CSV its reference holds: a column per
//! member, each cell spelled as a table authored in an app holds it - a
//! number as Rust prints it, shortest first, a vector's or a colour's
//! components separated by spaces, a truth value `true` or `false` - so a
//! reference reads as the table the user would see.

use crate::Result;
use runtime::{BufferData, Data};
use slots::Encoding;
use table::{CsvCells, cell_text};
use utils::{OptionExt, internal_error};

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
    // A column counted on the GPU is read back first (`HirReadBack`): the
    // runner reads the option it gives as what it holds (`held_outputs`).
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
                .map(|column| {
                    // Read back as a value of its ValueType holds it, whatever the column stores
                    // (a pixel's colour, linear), so spelled in that value's encoding.
                    let value = column.element_value(row)?;
                    let value_type = value.value_type();
                    let encoding =
                        (Encoding::of_cpu_value(value_type)).with_internal_context(|| {
                            format!("a {value_type:?} read back held no way on the CPU")
                        })?;
                    cell_text(&value, &encoding)
                })
                .collect::<Result<Vec<String>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    CsvCells::new(header.to_vec(), rows).to_csv()
}
