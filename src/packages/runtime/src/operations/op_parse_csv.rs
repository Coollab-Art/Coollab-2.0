use crate::jobs::{Job, JobLane};
use crate::prelude::*;
use slots::{IntWidth, SlotId, TypeKind};

/// Parses a CSV file's bytes into a Table: one column per column of
/// `schema`, in its order, each read from the CSV column whose header
/// gives its id ([`csv_header_ids`]), so the file's columns may come in any
/// order and the ones no column reads are left out. The schema is fixed
/// when compiling; a changed file is read again by its version, with no
/// recompile.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpParseCsv {
    pub label: Option<String>,
    pub bytes: InputPin<DtyBytes>,
    pub schema: Vec<CsvColumn>,
}

/// A column of a Table read from a CSV, and how its cells are stored.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CsvColumn {
    pub id: SlotId,
    /// One that [`csv_cell_encoding`] gives.
    pub encoding: Encoding,
}

/// How a CSV column of `kind` is stored, the one place it is decided: what
/// the op parses into and what a scene reading a CSV declares it produces.
/// Errs on a kind a CSV column can't hold yet.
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
/// `x_2`). What the op finds a column by, and what a scene proposes from a
/// header.
pub fn csv_header_ids<'a>(headers: impl IntoIterator<Item = &'a str>) -> Vec<SlotId> {
    SlotId::normalized_distinct(headers, &[])
}

impl ExecuteJob for OpParseCsv {
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let bytes = ctx.resolve(&self.bytes)?.0;
        let keys = (0..self.schema.len())
            .map(|index| ctx.output_key(index))
            .collect();
        let schema = self.schema.clone();
        Ok(Job {
            name: ctx.op_label()?.to_owned(),
            lane: JobLane::Cpu,
            run: Box::new(move || {
                Ok(parse_csv(&bytes, &schema, keys)?
                    .into_iter()
                    .map(Data::Buffer)
                    .collect())
            }),
        })
    }
}

impl OpTraits for OpParseCsv {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// The columns of `schema` read from the CSV in `bytes`, the column at each
/// index identified by the key at that index of `keys`. A user error names
/// the row and the column of a cell that does not parse.
pub fn parse_csv(bytes: &[u8], schema: &[CsvColumn], keys: Vec<Key>) -> Result<Vec<BufferData>> {
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        // A short row is reported as a missing cell, naming its column.
        .flexible(true)
        .from_reader(bytes);
    let header_ids = csv_header_ids(reader.headers().context("reading the CSV's header")?);
    let mut columns = schema
        .iter()
        .map(|column| {
            let index = header_ids
                .iter()
                .position(|id| *id == column.id)
                .with_context(|| format!("the CSV has no column `{}`", column.id))
                .fix(format!("add a column whose header is `{}`", column.id))?;
            Ok((index, column, ParsedCells::of(column.encoding)?))
        })
        .collect::<Result<Vec<_>>>()?;
    for (row_index, record) in reader.records().enumerate() {
        let row = row_index + 1;
        let record = record.with_context(|| format!("reading row {row} of the CSV"))?;
        for (index, column, cells) in &mut columns {
            let cell = record
                .get(*index)
                .with_context(|| format!("row {row} has no cell in the column `{}`", column.id))
                .fix("fill the row's missing cells")?;
            cells
                .push(cell)
                .with_context(|| format!("row {row}, column `{}`", column.id))?;
        }
    }
    Ok(columns
        .into_iter()
        .zip(keys)
        .map(|((_, _, cells), key)| cells.into_buffer(key))
        .collect())
}

/// The cells of one column parsed so far, stored as its encoding says.
enum ParsedCells {
    Numbers(Vec<f64>),
    Integers(Vec<i64>),
}

impl ParsedCells {
    /// Errs on an encoding [`csv_cell_encoding`] never gives.
    fn of(encoding: Encoding) -> Result<Self> {
        match encoding {
            Encoding::Number(FloatWidth::F64) => Ok(ParsedCells::Numbers(Vec::new())),
            Encoding::Integer(IntWidth::I64) => Ok(ParsedCells::Integers(Vec::new())),
            encoding => Err(internal_error!(
                "a CSV column stored as {encoding:?}, which `csv_cell_encoding` never gives"
            )),
        }
    }

    fn push(&mut self, cell: &str) -> Result<()> {
        match self {
            ParsedCells::Numbers(numbers) => numbers.push(
                cell.parse()
                    .ok()
                    .with_context(|| format!("`{cell}` is not a number"))
                    .fix("write a number in that cell")?,
            ),
            ParsedCells::Integers(integers) => integers.push(
                cell.parse()
                    .ok()
                    .with_context(|| format!("`{cell}` is not a whole number"))
                    .fix("write a whole number in that cell")?,
            ),
        }
        Ok(())
    }

    fn into_buffer(self, key: Key) -> BufferData {
        match self {
            ParsedCells::Numbers(numbers) => BufferData::from_cpu(key, numbers),
            ParsedCells::Integers(integers) => BufferData::from_cpu(key, integers),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(id: &str, kind: TypeKind) -> CsvColumn {
        CsvColumn {
            id: SlotId::new(id).unwrap(),
            encoding: csv_cell_encoding(kind).unwrap(),
        }
    }

    fn parse(csv: &str, schema: &[CsvColumn]) -> Result<Vec<BufferData>> {
        let keys = (0..schema.len()).map(|index| Key::of(&index)).collect();
        parse_csv(csv.as_bytes(), schema, keys)
    }

    /// Columns are found by their header's id, whatever their order in the
    /// file, and the file's other columns are left out.
    #[test]
    fn each_column_is_read_from_the_header_giving_its_id() {
        let csv = "Name, Weight ,Count\nstar,1.5,3\nwars, -2e1 ,4\n";
        let columns = parse(
            csv,
            &[
                column("count", TypeKind::Integer),
                column("weight", TypeKind::Number),
            ],
        )
        .unwrap();
        assert_eq!(columns[0].elements::<i64>().unwrap(), [3, 4]);
        assert_eq!(columns[1].elements::<f64>().unwrap(), [1.5, -20.0]);
    }

    #[test]
    fn two_headers_normalizing_alike_are_two_columns() {
        let csv = "x,X\n1,2\n";
        let columns = parse(
            csv,
            &[
                column("x_2", TypeKind::Number),
                column("x", TypeKind::Number),
            ],
        )
        .unwrap();
        assert_eq!(columns[0].elements::<f64>().unwrap(), [2.0]);
        assert_eq!(columns[1].elements::<f64>().unwrap(), [1.0]);
    }

    /// A file with a header and no row is an empty Table, not an error.
    #[test]
    fn a_header_alone_gives_empty_columns() {
        let columns = parse("weight\n", &[column("weight", TypeKind::Number)]).unwrap();
        assert!(columns[0].is_empty());
    }

    #[test]
    fn a_bad_cell_is_a_user_error_naming_its_row_and_column() {
        let csv = "weight,count\n1,2\n3,many\n";
        let error = parse(
            csv,
            &[
                column("weight", TypeKind::Number),
                column("count", TypeKind::Integer),
            ],
        )
        .unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        let message = error.to_string();
        assert!(message.contains("row 2"), "{message}");
        assert!(message.contains("count"), "{message}");
    }

    #[test]
    fn a_fraction_in_an_integer_column_is_refused() {
        assert!(parse("count\n1.5\n", &[column("count", TypeKind::Integer)]).is_err());
    }

    #[test]
    fn a_short_row_is_a_missing_cell() {
        let csv = "weight,count\n1,2\n3\n";
        let schema = [
            column("weight", TypeKind::Number),
            column("count", TypeKind::Integer),
        ];
        let error = parse(csv, &schema).unwrap_err();
        assert!(error.to_string().contains("row 2"), "{error}");
    }

    #[test]
    fn a_column_missing_from_the_file_is_an_error() {
        assert!(parse("weight\n1\n", &[column("count", TypeKind::Integer)]).is_err());
    }

    #[test]
    fn a_text_column_is_not_supported_yet() {
        let error = csv_cell_encoding(TypeKind::Text).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::Unsupported);
    }
}
