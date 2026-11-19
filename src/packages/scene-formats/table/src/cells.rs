//! A Table's rows as the text cells of its CSV, to edit by hand and write
//! back: what a table view edits.

use crate::ColumnDeclaration;
use runtime::operations::CsvRows;
use slots::{SlotId, TypeKind};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// The cells of a CSV, as text: each row as long as the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvCells {
    header: Vec<String>,
    /// What each column is found by: its header normalized
    /// (`SlotId::normalized_distinct`), as the runtime finds it - derived
    /// from `header` once, and again by each edit to it.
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

    fn new(header: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        let mut cells = Self {
            header,
            ids: Vec::new(),
            rows,
        };
        cells.derive_ids();
        cells
    }

    /// The same cells, each column headed by its id rather than by the text
    /// it was found by: what a table the user edits holds, so that no edit
    /// to one header shifts the id another gives (`x`, `X` give `x`, `x_2`,
    /// and `X` alone would give `x`).
    pub fn with_id_headers(self) -> Self {
        let header = self.ids.iter().map(SlotId::to_string).collect();
        Self { header, ..self }
    }

    /// No row, a column per declaration, each headed by its id.
    pub fn empty(columns: &[ColumnDeclaration]) -> Self {
        Self::new(
            columns.iter().map(|column| column.id.to_string()).collect(),
            Vec::new(),
        )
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

    /// Whether a column is found by `column`.
    pub fn has_column(&self, column: &SlotId) -> bool {
        self.column_index(column).is_some()
    }

    /// The cell of `row` (from 0) in the column at `index`
    /// ([`Self::column_index`]).
    pub fn cell_at(&self, row: usize, index: usize) -> Option<&str> {
        Some(self.rows.get(row)?.get(index)?.as_str())
    }

    fn derive_ids(&mut self) {
        self.ids = SlotId::normalized_distinct(self.header.iter().map(String::as_str), &[]);
    }

    fn column_index_or_err(&self, column: &SlotId) -> Result<usize> {
        self.column_index(column)
            .with_internal_context(|| format!("the table has no column `{column}`"))
    }

    fn verify_row(&self, row: usize) -> Result<()> {
        match row < self.rows.len() {
            true => Ok(()),
            false => Err(internal_error!(
                "the table has {} rows, no row {row}",
                self.rows.len()
            )),
        }
    }

    /// The cell of `row` (from 0) in `column`.
    pub fn cell(&self, row: usize, column: &SlotId) -> Option<&str> {
        self.cell_at(row, self.column_index(column)?)
    }

    pub fn set_cell(&mut self, row: usize, column: &SlotId, text: String) -> Result<()> {
        let index = self.column_index_or_err(column)?;
        self.verify_row(row)?;
        self.rows[row][index] = text;
        Ok(())
    }

    /// A row at `at` (the end at most), each cell what its column starts at
    /// ([`ColumnDeclaration::initial_cell_text`]), empty under a header no column
    /// reads.
    pub fn insert_row(&mut self, at: usize, columns: &[ColumnDeclaration]) -> Result<()> {
        if at > self.rows.len() {
            return Err(internal_error!(
                "a row inserted at {at}, past the table's {} rows",
                self.rows.len()
            ));
        }
        let mut row = vec![String::new(); self.header.len()];
        for column in columns {
            if let Some(index) = self.column_index(&column.id) {
                row[index] = column.initial_cell_text().to_owned();
            }
        }
        self.rows.insert(at, row);
        Ok(())
    }

    pub fn remove_row(&mut self, row: usize) -> Result<()> {
        self.verify_row(row)?;
        self.rows.remove(row);
        Ok(())
    }

    /// A column for `column`, last, each of its cells what the column starts
    /// at.
    pub fn add_column(&mut self, column: &ColumnDeclaration) -> Result<()> {
        if self.has_column(&column.id) {
            return Err(internal_error!(
                "the table has a column `{}` already",
                column.id
            ));
        }
        self.header.push(column.id.to_string());
        self.derive_ids();
        for row in &mut self.rows {
            row.push(column.initial_cell_text().to_owned());
        }
        Ok(())
    }

    pub fn remove_column(&mut self, column: &SlotId) -> Result<()> {
        let index = self.column_index_or_err(column)?;
        self.header.remove(index);
        self.derive_ids();
        for row in &mut self.rows {
            row.remove(index);
        }
        Ok(())
    }

    /// The column `from` headed by `to` instead: its cells stay.
    pub fn rename_column(&mut self, from: &SlotId, to: &SlotId) -> Result<()> {
        if from == to {
            return Ok(());
        }
        if self.has_column(to) {
            return Err(internal_error!("the table has a column `{to}` already"));
        }
        let index = self.column_index_or_err(from)?;
        self.header[index] = to.to_string();
        self.derive_ids();
        Ok(())
    }
}

impl ColumnDeclaration {
    /// What a cell of a new row or column starts at: a number column's 0.
    pub fn initial_cell_text(&self) -> &'static str {
        match self.kind {
            TypeKind::Number | TypeKind::Integer => "0",
            _ => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(id: &str) -> SlotId {
        SlotId::new(id).unwrap()
    }

    fn column(name: &str, kind: TypeKind) -> ColumnDeclaration {
        ColumnDeclaration::new(id(name), kind)
    }

    fn cells(csv: &str) -> CsvCells {
        CsvCells::parse(csv.as_bytes()).unwrap()
    }

    /// What is written back reads as it was: an edit changes only what it
    /// edits, quotes and commas included.
    #[test]
    fn cells_round_trip_through_a_csv() {
        let table = cells("word,weight\n\"star, wars\",1.5\nmoon,-3\n");
        assert_eq!(cells(&table.to_csv().unwrap()), table);
    }

    #[test]
    fn a_cell_is_found_by_its_columns_header_id() {
        let mut table = cells("Word Weight,count\n1,2\n");
        table
            .set_cell(0, &id("word_weight"), "7".to_owned())
            .unwrap();
        assert_eq!(table.cell(0, &id("word_weight")), Some("7"));
        assert_eq!(table.cell(0, &id("count")), Some("2"));
    }

    /// Removing or renaming a column never changes the id another column
    /// is found by, even two whose headers once normalized alike.
    #[test]
    fn with_id_headers_no_edit_shifts_another_columns_id() {
        let mut table = cells("x,X\n1,2\n").with_id_headers();
        table.remove_column(&id("x")).unwrap();
        assert_eq!(table.cell(0, &id("x_2")), Some("2"));

        let mut table = cells("x,X\n1,2\n").with_id_headers();
        table.rename_column(&id("x"), &id("size")).unwrap();
        assert_eq!(table.cell(0, &id("x_2")), Some("2"));
        assert_eq!(table.cell(0, &id("size")), Some("1"));
    }

    /// The editor reads a cell as the runtime does.
    #[test]
    fn cells_are_trimmed() {
        assert_eq!(cells(" x \n 1 \n").cell(0, &id("x")), Some("1"));
    }

    #[test]
    fn a_short_row_is_padded_and_a_long_one_refused() {
        assert_eq!(cells("x,y\n1\n").cell(0, &id("y")), Some(""));
        assert!(CsvCells::parse(b"x,y\n1,2,3\n").is_err());
    }

    #[test]
    fn a_new_row_starts_at_each_columns_initial_cell_text() {
        let columns = [
            column("x", TypeKind::Number),
            column("word", TypeKind::Text),
        ];
        let mut table = CsvCells::empty(&columns);
        table.insert_row(0, &columns).unwrap();
        assert_eq!(table.rows(), [vec!["0".to_owned(), String::new()]]);
        assert!(table.insert_row(5, &columns).is_err());
    }

    #[test]
    fn a_column_added_fills_every_row_and_removed_leaves_the_others() {
        let mut table = cells("x,y\n1,2\n3,4\n");
        table.add_column(&column("z", TypeKind::Integer)).unwrap();
        assert_eq!(table.cell(1, &id("z")), Some("0"));
        assert!(table.add_column(&column("x", TypeKind::Number)).is_err());

        table.remove_column(&id("x")).unwrap();
        assert_eq!(table.rows(), [vec!["2", "0"], vec!["4", "0"]]);
    }

    #[test]
    fn a_renamed_column_keeps_its_cells_and_refuses_a_taken_id() {
        let mut table = cells("x,y\n1,2\n");
        table.rename_column(&id("x"), &id("size")).unwrap();
        assert_eq!(table.cell(0, &id("size")), Some("1"));
        assert!(table.rename_column(&id("size"), &id("y")).is_err());
    }

    #[test]
    fn an_edit_out_of_the_table_is_refused() {
        let mut table = cells("x\n1\n");
        assert!(table.set_cell(1, &id("x"), "2".to_owned()).is_err());
        assert!(table.set_cell(0, &id("y"), "2".to_owned()).is_err());
        assert!(table.remove_row(1).is_err());
    }
}
