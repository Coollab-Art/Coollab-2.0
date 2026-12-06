use super::csv_reading::{csv_components, initial_cell_text, parse_bool_cell, parse_float_cell};
use crate::prelude::*;

/// The cells of one column of a Table parsed so far, held as its column's description
/// says: what reading a CSV and reading an authored table share.
pub(super) enum ParsedCells {
    /// A number, or a vector's or a colour's components, each cell's one
    /// after the other.
    Floats {
        stored: Stored,
        floats: Vec<f64>,
    },
    Integers(Vec<i64>),
    Bools(Vec<BoolByte>),
    Texts(TextColumnBuilder),
}

impl ParsedCells {
    /// Errs on a description `LeafType::column_storage` never gives.
    pub(super) fn of(held: Held) -> Result<Self> {
        match held {
            Held::Stored(
                stored @ (Stored::NUMBER_F64
                | Stored::VECTOR2_F64
                | Stored::VECTOR3_F64
                | Stored::VECTOR4_F64
                | Stored::SRGB_F64_OPAQUE
                | Stored::SRGB_F64_STRAIGHT),
            ) => Ok(ParsedCells::Floats {
                stored,
                floats: Vec::new(),
            }),
            Held::Stored(Stored::INTEGER_I64) => Ok(ParsedCells::Integers(Vec::new())),
            Held::Stored(Stored::BOOL_U8) => Ok(ParsedCells::Bools(Vec::new())),
            Held::Value(Encoding::Text) => Ok(ParsedCells::Texts(TextColumnBuilder::new())),
            held => Err(internal_error!(
                "a Table column held as {held:?}, which `LeafType::column_storage` never gives"
            )),
        }
    }

    /// A cell written whole, as an authored table holds it: a vector's or a
    /// colour's components separated by spaces (`0.5 1`). A number's
    /// surrounding spaces are not part of it.
    pub(super) fn push(&mut self, cell: &str) -> Result<()> {
        match self {
            ParsedCells::Floats { stored, .. } if csv_components(&stored.encoding()).is_some() => {
                // A cell has 4 components at most: no allocation per cell,
                // but for one of too many, which the error quotes.
                let mut parts = [""; 4];
                let mut count = 0;
                for part in cell.split_whitespace() {
                    let Some(slot) = parts.get_mut(count) else {
                        let parts: Vec<&str> = cell.split_whitespace().collect();
                        return self.push_components(&parts);
                    };
                    *slot = part;
                    count += 1;
                }
                self.push_components(parts.get(..count).unwrap_or_default())
            }
            ParsedCells::Floats { .. } | ParsedCells::Texts(_) => self.push_components(&[cell]),
            ParsedCells::Integers(integers) => {
                integers.push(
                    cell.trim()
                        .parse::<i64>()
                        .with_context(|| format!("`{cell}` is not a whole number"))
                        .fix("write a whole number in that cell")?,
                );
                Ok(())
            }
            ParsedCells::Bools(bools) => {
                bools.push(parse_bool_cell(cell)?.into());
                Ok(())
            }
        }
    }

    /// A cell of one part per component, each read from a CSV column of its
    /// own (`csv_column_ids`); a cell of one value is one part.
    pub(super) fn push_components(&mut self, parts: &[&str]) -> Result<()> {
        match self {
            ParsedCells::Floats { stored, floats } => {
                parse_float_cell(&stored.encoding(), parts, floats)
            }
            ParsedCells::Integers(_) | ParsedCells::Bools(_) => match parts {
                [cell] => self.push(cell),
                parts => Err(internal_error!(
                    "a whole number or a truth value is read from {} parts",
                    parts.len()
                )),
            },
            ParsedCells::Texts(texts) => match parts {
                [cell] => {
                    texts.push(cell);
                    Ok(())
                }
                parts => Err(internal_error!("a text is read from {} parts", parts.len())),
            },
        }
    }

    /// `count` cells of what a cell nobody wrote holds
    /// ([`super::initial_cell_text`]).
    pub(super) fn push_initial(&mut self, count: usize) -> Result<()> {
        let initial = initial_cell_text(&self.encoding());
        for _ in 0..count {
            self.push(initial)?;
        }
        Ok(())
    }

    /// What each of its cells means.
    fn encoding(&self) -> Encoding {
        match self {
            ParsedCells::Floats { stored, .. } => stored.encoding(),
            ParsedCells::Integers(_) => Encoding::Integer,
            ParsedCells::Bools(_) => Encoding::Bool,
            ParsedCells::Texts(_) => Encoding::Text,
        }
    }

    pub(super) fn into_buffer(self, key: Key) -> Result<BufferData> {
        Ok(match self {
            ParsedCells::Floats { stored, floats } => {
                BufferData::from_cpu_bytes(key, stored, bytemuck::cast_slice(&floats))?
            }
            ParsedCells::Integers(integers) => BufferData::from_cpu(key, integers),
            ParsedCells::Bools(bools) => BufferData::from_cpu(key, bools),
            ParsedCells::Texts(texts) => BufferData::from_texts(key, texts.build()),
        })
    }
}
