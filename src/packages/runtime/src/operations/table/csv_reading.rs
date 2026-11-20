use crate::prelude::*;
use slots::{BoolWidth, IntWidth, SimpleType, SlotId, TypeKind};
use std::ops::RangeInclusive;

/// How a parsed cell of a Table's column of type `column` is stored, its
/// shape aside. Errs on a type a column can't hold yet.
pub fn csv_cell_encoding(column: &SimpleType) -> Result<Encoding> {
    let with_alpha = column.wrappers().with_alpha;
    let encoding = match column.kind() {
        TypeKind::Number => Encoding::Number(FloatWidth::F64),
        TypeKind::Integer => Encoding::Integer(IntWidth::I64),
        TypeKind::Text => Encoding::Text,
        TypeKind::Bool => Encoding::Bool(BoolWidth::Native),
        TypeKind::Vector2 => Encoding::Vector2(FloatWidth::F64),
        TypeKind::Vector3 => Encoding::Vector3(FloatWidth::F64),
        TypeKind::Vector4 => Encoding::Vector4(FloatWidth::F64),
        // What a CSV's colours usually are, as a picker shows them.
        TypeKind::SdrColor => {
            return Ok(Encoding::SdrColor {
                width: NormalizedWidth::F64,
                space: ColorSpace::Srgb,
                alpha: match with_alpha {
                    true => AlphaEncoding::Straight,
                    false => AlphaEncoding::Opaque,
                },
            });
        }
        kind => return Err(unsupported_error!("a Table's column of {kind:?}")),
    };
    match with_alpha {
        true => Err(unsupported_error!(
            "a Table's column of {:?} with alpha",
            column.kind()
        )),
        false => Ok(encoding),
    }
}

/// The names of the components a cell stored as `encoding` holds, each
/// read from a CSV column of its own (`position x`, `position y`); `None`
/// for a cell of one value, read from one CSV column.
pub fn csv_components(encoding: &Encoding) -> Option<&'static [&'static str]> {
    match encoding {
        Encoding::Vector2(_) => Some(&["x", "y"]),
        Encoding::Vector3(_) => Some(&["x", "y", "z"]),
        Encoding::Vector4(_) => Some(&["x", "y", "z", "w"]),
        Encoding::SdrColor { alpha, .. } => match alpha.has_alpha() {
            true => Some(&["r", "g", "b", "a"]),
            false => Some(&["r", "g", "b"]),
        },
        _ => None,
    }
}

/// The ids of the CSV columns a Table's column `id` stored as `encoding`
/// reads: its own, or one per component, `<id>_<component>`
/// ([`csv_components`]) - what a header `position x`, `Position.X` or
/// `position_x` normalizes to.
pub fn csv_column_ids(id: &SlotId, encoding: &Encoding) -> Result<Vec<SlotId>> {
    match csv_components(encoding) {
        Some(components) => components
            .iter()
            .map(|component| SlotId::new(format!("{id}_{component}")))
            .collect(),
        None => Ok(vec![id.clone()]),
    }
}

/// What a cell stored as `encoding` that nobody wrote holds, as text: 0
/// for each number but a colour's alpha, 1, false for a truth value, and no
/// text otherwise.
pub fn initial_cell_text(encoding: &Encoding) -> &'static str {
    match encoding {
        Encoding::Bool(_) => bool_cell_text(false),
        Encoding::Number(_) | Encoding::Integer(_) => "0",
        Encoding::Vector2(_) => "0 0",
        Encoding::Vector3(_) => "0 0 0",
        Encoding::Vector4(_) => "0 0 0 0",
        Encoding::SdrColor { alpha, .. } => match alpha.has_alpha() {
            true => "0 0 0 1",
            false => "0 0 0",
        },
        _ => "",
    }
}

/// The numbers a cell stored as `encoding` holds, `parts` one per component,
/// appended to `floats`: what reading a CSV, an authored table and proposing
/// a CSV's columns share, so they agree on what a cell holds. A user error
/// on a part that is not a number, as many parts as components, or a
/// colour's component outside [0, 1]; then nothing is appended. Errs on an
/// encoding holding no float.
pub fn parse_float_cell(encoding: &Encoding, parts: &[&str], floats: &mut Vec<f64>) -> Result<()> {
    let (count, range) = float_cell_layout(encoding).with_internal_context(|| {
        format!("a Table's cell stored as {encoding:?} is read as numbers")
    })?;
    if parts.len() != count {
        return Err(user_error!(
            "`{}` holds {} numbers, not {count}",
            parts.join(" "),
            parts.len()
        )
        .fix(format!(
            "write {count} numbers in that cell, separated by spaces"
        )));
    }
    let start = floats.len();
    for part in parts {
        let parsed = part
            .trim()
            .parse::<f64>()
            .with_context(|| format!("`{part}` is not a number"))
            .fix("write a number in that cell")
            .and_then(|number| match &range {
                Some(range) if !range.contains(&number) => Err(user_error!(
                    "`{part}` is not between {} and {}, as a colour's components are",
                    range.start(),
                    range.end()
                )
                .fix("write each of the colour's components between 0 and 1")),
                _ => Ok(number),
            });
        match parsed {
            Ok(number) => floats.push(number),
            Err(error) => {
                floats.truncate(start);
                return Err(error);
            }
        }
    }
    Ok(())
}

/// A cell holding a truth value: `true` or `false`, in any case - what a
/// spreadsheet writes as `TRUE`. A user error on any other text.
pub fn parse_bool_cell(cell: &str) -> Result<bool> {
    let cell = cell.trim();
    if cell.eq_ignore_ascii_case("true") {
        Ok(true)
    } else if cell.eq_ignore_ascii_case("false") {
        Ok(false)
    } else {
        Err(user_error!("`{cell}` is neither true nor false")
            .fix("write true or false in that cell"))
    }
}

/// How a cell holding `value` is written, which [`parse_bool_cell`] reads
/// back.
pub fn bool_cell_text(value: bool) -> &'static str {
    match value {
        true => "true",
        false => "false",
    }
}

/// How many floats a cell stored as `encoding` holds, and the range each is
/// in when it has one; `None` for a cell of no float.
fn float_cell_layout(encoding: &Encoding) -> Option<(usize, Option<RangeInclusive<f64>>)> {
    match encoding {
        Encoding::Number(_) => Some((1, None)),
        Encoding::Vector2(_) | Encoding::Vector3(_) | Encoding::Vector4(_) => {
            Some((csv_components(encoding)?.len(), None))
        }
        Encoding::SdrColor { .. } => Some((csv_components(encoding)?.len(), Some(0.0..=1.0))),
        _ => None,
    }
}

/// The header of a CSV, then its rows one at a time, read the one way every
/// reader of a Table's CSV must, so they all agree on what a cell holds:
/// each cell trimmed, a short row padded with empty cells, and a row longer
/// than the header refused, since its extra cells are under no column. Each
/// column's id is its header normalized, two headers normalizing alike kept
/// apart (`SlotId::normalized_distinct`).
pub struct CsvRows<'a> {
    reader: csv::Reader<&'a [u8]>,
    header: csv::StringRecord,
    /// The row last read, its storage reused for the next.
    record: csv::StringRecord,
    /// The number of the row last read, from 1, the header not counted.
    row: usize,
}

impl<'a> CsvRows<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self> {
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .flexible(true)
            .from_reader(bytes);
        let header = reader
            .headers()
            .context("reading the CSV's header")?
            .clone();
        Ok(Self {
            reader,
            header,
            record: csv::StringRecord::new(),
            row: 0,
        })
    }

    pub fn header(&self) -> &csv::StringRecord {
        &self.header
    }

    /// The next row and its number, from 1 (which the errors name), the
    /// header not counted; `None` past the last.
    pub fn next_row(&mut self) -> Result<Option<(usize, &csv::StringRecord)>> {
        let row = self.row + 1;
        let is_read = self
            .reader
            .read_record(&mut self.record)
            .with_context(|| format!("reading row {row} of the CSV"))?;
        if !is_read {
            return Ok(None);
        }
        self.row = row;
        let width = self.header.len();
        if self.record.len() > width {
            return Err(user_error!(
                "row {row} of the CSV has {} cells, more than its header's {width}",
                self.record.len()
            )
            .fix("give the extra cells a header, or remove them"));
        }
        while self.record.len() < width {
            self.record.push_field("");
        }
        Ok(Some((row, &self.record)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(csv: &str) -> Result<Vec<Vec<String>>> {
        let mut csv = CsvRows::read(csv.as_bytes())?;
        let mut rows = Vec::new();
        while let Some((_, row)) = csv.next_row()? {
            rows.push(row.iter().map(str::to_owned).collect());
        }
        Ok(rows)
    }

    /// What a spreadsheet writes reads too; what is written reads back.
    #[test]
    fn a_truth_value_is_true_or_false_in_any_case() {
        assert!(parse_bool_cell(" TRUE ").unwrap());
        assert!(!parse_bool_cell("False").unwrap());
        assert!(parse_bool_cell("1").is_err());
        assert!(parse_bool_cell("").is_err());
        for value in [true, false] {
            assert_eq!(parse_bool_cell(bool_cell_text(value)).unwrap(), value);
        }
    }

    #[test]
    fn cells_are_trimmed_and_a_short_row_padded() {
        assert_eq!(rows(" x , y \n 1 \n").unwrap(), [vec!["1", ""]]);
    }

    /// Its extra cells would be under no column: dropped by a reader, lost
    /// by a writer.
    #[test]
    fn a_row_longer_than_the_header_is_refused() {
        assert!(rows("x,y\n1,2,3\n").is_err());
    }
}
