use crate::prelude::*;
use slots::{IntWidth, SlotId, TypeKind};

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

/// The id each of a CSV's `headers` gives its column, in order: its header
/// normalized, two headers normalizing alike kept apart (`x`, `X` give `x`,
/// `x_2`). A header that is an id already gives itself.
pub fn csv_header_ids<'a>(headers: impl IntoIterator<Item = &'a str>) -> Vec<SlotId> {
    SlotId::normalized_distinct(headers, &[])
}

/// The header of the CSV in `bytes`, then its rows, read the one way every
/// reader of a Table's CSV must, so they all agree on what a cell holds:
/// each cell trimmed, a short row padded with empty cells, and a row longer
/// than the header refused, since its extra cells are under no column. Rows
/// are numbered from 1 in the errors, the header not counted.
pub fn read_csv(
    bytes: &[u8],
) -> Result<(
    csv::StringRecord,
    impl Iterator<Item = Result<csv::StringRecord>> + '_,
)> {
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(true)
        .from_reader(bytes);
    let header = reader
        .headers()
        .context("reading the CSV's header")?
        .clone();
    let width = header.len();
    let rows = reader
        .into_records()
        .enumerate()
        .map(move |(row_index, record)| {
            let row = row_index + 1;
            let mut record = record.with_context(|| format!("reading row {row} of the CSV"))?;
            if record.len() > width {
                return Err(user_error!(
                    "row {row} of the CSV has {} cells, more than its header's {width}",
                    record.len()
                )
                .fix("give the extra cells a header, or remove them"));
            }
            while record.len() < width {
                record.push_field("");
            }
            Ok(record)
        });
    Ok((header, rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(csv: &str) -> Result<Vec<Vec<String>>> {
        let (_, rows) = read_csv(csv.as_bytes())?;
        rows.map(|row| Ok(row?.iter().map(str::to_owned).collect()))
            .collect()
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

    #[test]
    fn a_header_that_is_an_id_gives_itself() {
        let ids = csv_header_ids(["x_2", "x"]);
        let ids: Vec<&str> = ids.iter().map(SlotId::as_str).collect();
        assert_eq!(ids, ["x_2", "x"]);
    }
}
