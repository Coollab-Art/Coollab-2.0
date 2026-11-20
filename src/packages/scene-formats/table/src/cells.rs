//! A CSV's cells, as text: what importing one reads, and exporting a table
//! writes.

use runtime::operations::{CsvRows, csv_column_ids};
use slots::{SimpleType, SlotId};
use utils::{Result, ResultExt};

/// The cells of a CSV, as text: each row as long as the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvCells {
    header: Vec<String>,
    /// What each column is found by: its header normalized
    /// (`SlotId::normalized_distinct`), as the runtime finds it.
    ids: Vec<SlotId>,
    rows: Vec<Vec<String>>,
}

impl CsvCells {
    /// Read as the runtime reads a Table's CSV ([`CsvRows`]): cells trimmed,
    /// a short row padded with empty cells, a row longer than the header
    /// refused.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut csv = CsvRows::read(bytes)?;
        let header = csv.header().iter().map(str::to_owned).collect();
        let mut rows = Vec::new();
        while let Some((_, row)) = csv.next_row()? {
            rows.push(row.iter().map(str::to_owned).collect());
        }
        Ok(Self::new(header, rows))
    }

    /// Each row as long as `header`.
    pub fn new(header: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        let ids = SlotId::normalized_distinct(header.iter().map(String::as_str), &[]);
        Self { header, ids, rows }
    }

    pub fn to_csv(&self) -> Result<String> {
        let mut writer = csv::Writer::from_writer(Vec::new());
        for record in std::iter::once(&self.header).chain(&self.rows) {
            writer
                .write_record(record)
                .internal_context("could not write a CSV")?;
        }
        let bytes = writer
            .into_inner()
            .internal_context("could not write a CSV")?;
        String::from_utf8(bytes).internal_context("a CSV written from text is not text")
    }

    pub fn rows(&self) -> &[Vec<String>] {
        &self.rows
    }

    /// The index of the column `column` reads, by its header.
    pub fn column_index(&self, column: &SlotId) -> Option<usize> {
        self.ids.iter().position(|id| id == column)
    }

    /// The indexes of the columns a column `id` of `column_type` reads, as
    /// the runtime reads them: one per component of a vector's or a
    /// colour's (`csv_column_ids`), its own otherwise. `None` when one is
    /// missing.
    pub fn component_column_indexes(
        &self,
        id: &SlotId,
        column_type: &SimpleType,
    ) -> Result<Option<Vec<usize>>> {
        let ids = match column_type.column_encoding() {
            Ok(encoding) => csv_column_ids(id, &encoding)?,
            // No table holds it: it is left out of the Table anyway.
            Err(_) => vec![id.clone()],
        };
        Ok(ids.iter().map(|id| self.column_index(id)).collect())
    }

    /// The cell of `row` (from 0) in `column`.
    pub fn cell(&self, row: usize, column: &SlotId) -> Option<&str> {
        Some(
            self.rows
                .get(row)?
                .get(self.column_index(column)?)?
                .as_str(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(id: &str) -> SlotId {
        SlotId::new(id).unwrap()
    }

    fn cells(csv: &str) -> CsvCells {
        CsvCells::parse(csv.as_bytes()).unwrap()
    }

    /// What is written reads back as it was, quotes and commas included.
    #[test]
    fn cells_round_trip_through_a_csv() {
        let table = cells("word,weight\n\"star, wars\",1.5\nmoon,-3\n");
        assert_eq!(cells(&table.to_csv().unwrap()), table);
    }

    #[test]
    fn a_cell_is_found_by_its_columns_header_id() {
        let table = cells("Word Weight,count,X,x\n1,2,3,4\n");
        assert_eq!(table.cell(0, &id("word_weight")), Some("1"));
        assert_eq!(table.cell(0, &id("x_2")), Some("4"));
    }

    /// Read as the runtime reads it.
    #[test]
    fn cells_are_trimmed() {
        assert_eq!(cells(" x \n 1 \n").cell(0, &id("x")), Some("1"));
    }

    #[test]
    fn a_short_row_is_padded_and_a_long_one_refused() {
        assert_eq!(cells("x,y\n1\n").cell(0, &id("y")), Some(""));
        assert!(CsvCells::parse(b"x,y\n1,2,3\n").is_err());
    }
}
