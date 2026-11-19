use crate::prelude::*;
use slots::{IntWidth, TypeKind};

/// How a parsed cell of a CSV column of `kind` is stored. Errs on a kind a
/// CSV column can't hold yet.
pub fn csv_cell_encoding(kind: TypeKind) -> Result<Encoding> {
    match kind {
        TypeKind::Number => Ok(Encoding::Number(FloatWidth::F64)),
        TypeKind::Integer => Ok(Encoding::Integer(IntWidth::I64)),
        // TODO(Tables) a column of text: a `BufferData` holds only plain
        // numbers (`bytemuck::Pod`), and a string has no fixed size.
        TypeKind::Text => Err(unsupported_error!("a Table column of text")),
        kind => Err(unsupported_error!("a CSV column of {kind:?}")),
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
