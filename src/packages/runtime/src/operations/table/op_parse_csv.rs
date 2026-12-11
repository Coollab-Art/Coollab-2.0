use super::csv_reading::{CsvRows, csv_column_ids};
use super::parsed_cells::ParsedCells;
use crate::jobs::{Job, JobLane, JobPriority, JobSuccession, JobWork};
use crate::prelude::*;
use slots::SlotId;

/// Parses a CSV file's bytes into a Table: one column per column of
/// `schema`, in its order, each read from the CSV column whose header
/// gives its id ([`CsvRows`]) - a vector's or a colour's from one CSV
/// column per component ([`super::csv_column_ids`]) - so the file's
/// columns may come in any order and the ones no column reads are left
/// out. The schema is fixed
/// when compiling; a changed file is read again by its version, with no
/// recompile.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpParseCsv {
    pub bytes: InputPin<DtyBytes>,
    pub schema: Vec<CsvColumn>,
}

/// A column of a Table read from a CSV, and how its cells are stored.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CsvColumn {
    pub id: SlotId,
    /// One that `LeafType::column_storage` gives.
    pub held: Held,
}

/// A CSV of `schema`'s columns and no row: its header alone, each column's
/// CSV columns named as they are read (`csv_column_ids`).
pub fn csv_header(schema: &[CsvColumn]) -> Result<String> {
    let mut header = schema
        .iter()
        .map(|column| csv_column_ids(&column.id, &column.held.encoding()))
        .collect::<Result<Vec<_>>>()?
        .concat()
        .iter()
        .map(SlotId::as_str)
        .collect::<Vec<_>>()
        .join(",");
    header.push('\n');
    Ok(header)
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
            priority: JobPriority::Awaited,
            work: JobWork::Compute(Box::new(move || {
                Ok(parse_csv(&bytes, &schema, keys)?
                    .into_iter()
                    .map(Data::Buffer)
                    .collect())
            })),
        })
    }

    fn succession(&self) -> JobSuccession {
        JobSuccession::StartAtOnce
    }
}

impl OpTraits for OpParseCsv {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// The columns of `schema` read from the CSV in `bytes`, the column at each
/// index identified by the key at that index of `keys`. A user error names
/// the row and the column of a cell that does not parse.
fn parse_csv(bytes: &[u8], schema: &[CsvColumn], keys: Vec<Key>) -> Result<Vec<BufferData>> {
    let mut csv = CsvRows::read(bytes)?;
    let mut columns = schema
        .iter()
        .map(|column| {
            let csv_positions = csv_column_ids(&column.id, &column.held.encoding())?
                .into_iter()
                .map(|csv_id| {
                    csv.ids()
                        .iter()
                        .position(|id| *id == csv_id)
                        .with_context(|| format!("the CSV has no column `{csv_id}`"))
                        .fix(format!("add a column whose header is `{csv_id}`"))
                })
                .collect::<Result<Vec<_>>>()?;
            Ok((csv_positions, column, ParsedCells::of(column.held)?))
        })
        .collect::<Result<Vec<_>>>()?;
    while let Some((row, record)) = csv.next_row()? {
        for (csv_positions, column, cells) in &mut columns {
            // A cell has 4 components at most: no allocation per cell.
            let mut parts = [""; 4];
            for (part, &csv_position) in parts.iter_mut().zip(csv_positions.iter()) {
                *part = record.get(csv_position).with_internal_context(|| {
                    format!("row {row} has no cell in the column `{}`", column.id)
                })?;
            }
            let parts = parts.get(..csv_positions.len()).with_internal_context(|| {
                format!("the column `{}` has more than 4 components", column.id)
            })?;
            cells
                .push_components(parts)
                .with_context(|| format!("row {row}, column `{}`", column.id))?;
        }
    }
    columns
        .into_iter()
        .zip(keys)
        .map(|((_, _, cells), key)| cells.into_buffer(key))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{LeafType, ValueType};

    fn column(id: &str, value_type: ValueType) -> CsvColumn {
        CsvColumn {
            id: SlotId::new(id).unwrap(),
            held: LeafType::single(value_type).column_storage().unwrap(),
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
                column("count", ValueType::Integer),
                column("weight", ValueType::Number),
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
                column("x_2", ValueType::Number),
                column("x", ValueType::Number),
            ],
        )
        .unwrap();
        assert_eq!(columns[0].elements::<f64>().unwrap(), [2.0]);
        assert_eq!(columns[1].elements::<f64>().unwrap(), [1.0]);
    }

    /// A file with a header and no row is an empty Table, not an error.
    #[test]
    fn a_header_alone_gives_empty_columns() {
        let columns = parse("weight\n", &[column("weight", ValueType::Number)]).unwrap();
        assert_eq!(columns[0].known_len().unwrap(), 0);
    }

    #[test]
    fn a_bad_cell_is_a_user_error_naming_its_row_and_column() {
        let csv = "weight,count\n1,2\n3,many\n";
        let error = parse(
            csv,
            &[
                column("weight", ValueType::Number),
                column("count", ValueType::Integer),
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
        assert!(parse("count\n1.5\n", &[column("count", ValueType::Integer)]).is_err());
    }

    #[test]
    fn a_short_rows_missing_cell_is_not_a_number() {
        let csv = "weight,count\n1,2\n3\n";
        let schema = [
            column("weight", ValueType::Number),
            column("count", ValueType::Integer),
        ];
        let error = parse(csv, &schema).unwrap_err();
        assert!(error.to_string().contains("row 2"), "{error}");
    }

    #[test]
    fn a_column_missing_from_the_file_is_an_error() {
        assert!(parse("weight\n1\n", &[column("count", ValueType::Integer)]).is_err());
    }

    /// A text cell is read as it is, trimmed as every cell is, a number in
    /// it included.
    #[test]
    fn a_text_column_holds_its_cells_as_written() {
        let csv = "word,weight\n star ,1\n42,2\n,3\n";
        let columns = parse(csv, &[column("word", ValueType::Text)]).unwrap();
        let words: Vec<&str> = columns[0].texts().unwrap().iter().collect();
        assert_eq!(words, ["star", "42", ""]);
    }

    /// `true` or `false` in any case, read back as truth values one row at a
    /// time; another cell is the user's to fix.
    #[test]
    fn a_bool_column_holds_true_or_false() {
        let csv = "shown\ntrue\nFALSE\n";
        let columns = parse(csv, &[column("shown", ValueType::Bool)]).unwrap();
        let shown: Vec<bool> = columns[0]
            .elements::<BoolByte>()
            .unwrap()
            .iter()
            .map(|shown| shown.get())
            .collect();
        assert_eq!(shown, [true, false]);
        assert_eq!(
            columns[0].element_value(0).unwrap(),
            slots::prelude::Value::Bool(slots::prelude::BoolValue(true))
        );
        let error = parse("shown\nyes\n", &[column("shown", ValueType::Bool)]).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    /// Whatever the components' order in the file, or how their headers
    /// spell them.
    #[test]
    fn a_vector_column_is_read_from_a_column_per_component() {
        let csv = "Position.Y,name,position x\n2,star,1\n-4,moon,3.5\n";
        let columns = parse(csv, &[column("position", ValueType::Vector2)]).unwrap();
        assert_eq!(
            columns[0].elements::<[f64; 2]>().unwrap(),
            [[1.0, 2.0], [3.5, -4.0]]
        );
    }

    #[test]
    fn a_colour_column_holds_its_alpha_only_when_declared_with_it() {
        let csv = "color r,color g,color b,color a\n1,0.5,0,0.25\n";
        let opaque = column("color", ValueType::Color);
        let straight = CsvColumn {
            held: LeafType::single(ValueType::Color)
                .with_alpha()
                .column_storage()
                .unwrap(),
            ..opaque.clone()
        };
        let columns = parse(csv, &[opaque, straight]).unwrap();
        assert_eq!(
            columns[0].elements::<OpaqueSrgbF64>().unwrap(),
            [OpaqueSrgbF64([1.0, 0.5, 0.0])]
        );
        assert_eq!(
            columns[1].elements::<StraightSrgbF64>().unwrap(),
            [StraightSrgbF64([1.0, 0.5, 0.0, 0.25])]
        );
    }

    #[test]
    fn a_colour_component_outside_0_to_1_is_a_user_error() {
        let error = parse("c r,c g,c b\n255,0,0\n", &[column("c", ValueType::Color)]).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    #[test]
    fn a_vector_missing_a_component_column_is_an_error() {
        let csv = "position x,position y\n1,2\n";
        assert!(parse(csv, &[column("position", ValueType::Vector3)]).is_err());
    }
}
