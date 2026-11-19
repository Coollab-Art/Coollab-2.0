use crate::prelude::*;
use slots::IntWidth;

/// The cells of one column of a Table parsed so far, stored as its encoding
/// says: what reading a CSV and reading an authored table share.
pub(super) enum ParsedCells {
    Numbers(Vec<f64>),
    Integers(Vec<i64>),
    Texts(TextColumnBuilder),
}

impl ParsedCells {
    /// Errs on an encoding [`super::csv_cell_encoding`] never gives.
    pub(super) fn of(encoding: Encoding) -> Result<Self> {
        match encoding {
            Encoding::Number(FloatWidth::F64) => Ok(ParsedCells::Numbers(Vec::new())),
            Encoding::Integer(IntWidth::I64) => Ok(ParsedCells::Integers(Vec::new())),
            Encoding::Text => Ok(ParsedCells::Texts(TextColumnBuilder::new())),
            encoding => Err(internal_error!(
                "a Table column stored as {encoding:?}, which `csv_cell_encoding` never gives"
            )),
        }
    }

    /// A number's surrounding spaces are not part of it.
    pub(super) fn push(&mut self, cell: &str) -> Result<()> {
        match self {
            ParsedCells::Numbers(numbers) => numbers.push(
                cell.trim()
                    .parse::<f64>()
                    .with_context(|| format!("`{cell}` is not a number"))
                    .fix("write a number in that cell")?,
            ),
            ParsedCells::Integers(integers) => integers.push(
                cell.trim()
                    .parse::<i64>()
                    .with_context(|| format!("`{cell}` is not a whole number"))
                    .fix("write a whole number in that cell")?,
            ),
            ParsedCells::Texts(texts) => texts.push(cell),
        }
        Ok(())
    }

    /// `count` cells of what a cell nobody wrote holds: 0, or no text.
    pub(super) fn push_initial(&mut self, count: usize) {
        match self {
            ParsedCells::Numbers(numbers) => numbers.extend(std::iter::repeat_n(0.0, count)),
            ParsedCells::Integers(integers) => integers.extend(std::iter::repeat_n(0, count)),
            ParsedCells::Texts(texts) => {
                for _ in 0..count {
                    texts.push("");
                }
            }
        }
    }

    pub(super) fn into_buffer(self, key: Key) -> BufferData {
        match self {
            ParsedCells::Numbers(numbers) => BufferData::from_cpu(key, numbers),
            ParsedCells::Integers(integers) => BufferData::from_cpu(key, integers),
            ParsedCells::Texts(texts) => BufferData::from_texts(key, texts.build()),
        }
    }
}
