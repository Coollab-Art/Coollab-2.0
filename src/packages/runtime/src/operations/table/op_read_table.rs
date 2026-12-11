use super::parsed_cells::ParsedCells;
use crate::jobs::{Job, JobLane, JobPriority, JobSuccession, JobWork};
use crate::prelude::*;
use crate::tables::{ColumnId, TableCells, TableCellsSource};

/// Reads an authored table - from the simulation's tables store
/// (`AuthoredTables`), or its own constant cells - into a Table: one column per
/// column of `schema`, in its order, each found by its id, its cells parsed as
/// it is stored. A stored one is keyed by the table's version
/// (`KeyKind::TableVersion`), so an edit to the cells is read again with no
/// recompile.
///
/// The schema is the executable's and the cells the store's, which may be newer:
/// a schema edit is read before the recompile it starts lands. A column the
/// store lacks - removed since - or holds for another description - retyped
/// since - is read as cells nobody wrote, rather than failing the frames until
/// the recompile.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpReadTable {
    pub source: TableCellsSource,
    #[keyed_by(hash_schema)]
    pub schema: Vec<TableColumn>,
}

/// Keys `schema` by what reads the cells, each column's id and description:
/// its name only says which column an error is about, so renaming a column
/// keeps the key of what reads it, and the states seeded from it.
fn hash_schema<H: std::hash::Hasher>(schema: &[TableColumn], hasher: &mut H) {
    use std::hash::Hash;
    for column in schema {
        column.id.hash(hasher);
        column.held.hash(hasher);
    }
}

/// A column of a Table read from the tables store, and how its cells are
/// stored.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TableColumn {
    pub id: ColumnId,
    /// What the user calls it: what an error names.
    pub name: String,
    /// One that `LeafType::column_storage` gives.
    pub held: Held,
}

impl ExecuteJob for OpReadTable {
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let cells = match &self.source {
            TableCellsSource::Stored { table } => {
                let (_, cells) = (ctx.shared.tables.get(*table)).with_internal_context(|| {
                    format!("the tables store lacks {table}: its app fills it in before a frame")
                })?;
                cells.clone()
            }
            TableCellsSource::Constant(cells) => cells.clone(),
        };
        let keys = (0..self.schema.len())
            .map(|index| ctx.output_key(index))
            .collect();
        let schema = self.schema.clone();
        Ok(Job {
            name: ctx.op_label()?.to_owned(),
            lane: JobLane::Cpu,
            priority: JobPriority::Awaited,
            work: JobWork::Compute(Box::new(move || {
                Ok(read_table(&cells, &schema, keys)?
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

impl OpTraits for OpReadTable {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        // An executable's warm-up has no tables store: only a frame has one.
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|op| match &op.source {
            TableCellsSource::Stored { table, .. } => KeyKind::TableVersion { table: *table },
            TableCellsSource::Constant(_) => KeyKind::Pure,
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// The columns of `schema` read from `cells`, the column at each index
/// identified by the key at that index of `keys`. A user error names the
/// row and the column of a cell that does not parse.
fn read_table(
    cells: &TableCells,
    schema: &[TableColumn],
    keys: Vec<Key>,
) -> Result<Vec<BufferData>> {
    schema
        .iter()
        .zip(keys)
        .map(|(column, key)| {
            let mut parsed = ParsedCells::of(column.held)?;
            match cells.columns.get(&column.id) {
                Some(cells) if cells.held == column.held => {
                    for (row, text) in cells.texts.iter().enumerate() {
                        parsed.push(text).with_context(|| {
                            format!("row {}, column `{}`", row + 1, column.name)
                        })?;
                    }
                }
                Some(_) | None => parsed.push_initial(cells.row_count)?,
            }
            parsed.into_buffer(key)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::ColumnCells;
    use slots::{LeafType, ValueType};

    const WEIGHT: ColumnId = ColumnId::from_raw(1);
    const WORD: ColumnId = ColumnId::from_raw(2);

    fn column(id: ColumnId, value_type: ValueType) -> TableColumn {
        TableColumn {
            id,
            name: id.to_string(),
            held: LeafType::single(value_type).column_storage().unwrap(),
        }
    }

    /// Each column's cells, written for a column of its ValueType.
    fn cells(columns: &[(ColumnId, ValueType, &[&str])]) -> TableCells {
        TableCells {
            row_count: columns.first().map_or(0, |(_, _, texts)| texts.len()),
            columns: (columns.iter())
                .map(|(id, value_type, texts)| {
                    let cells = ColumnCells {
                        held: column(*id, *value_type).held,
                        texts: texts.iter().map(|text| (*text).to_owned()).collect(),
                    };
                    (*id, cells)
                })
                .collect(),
        }
    }

    fn read(cells: &TableCells, schema: &[TableColumn]) -> Result<Vec<BufferData>> {
        let keys = (0..schema.len()).map(|index| Key::of(&index)).collect();
        read_table(cells, schema, keys)
    }

    /// A rename reads the same cells: what reads them keeps its key.
    #[test]
    fn a_column_s_name_is_not_keyed() {
        let configuration_key = |name: &str| {
            let op = OpReadTable {
                source: TableCellsSource::Stored {
                    table: crate::TableId::from_raw(1),
                },
                schema: vec![TableColumn {
                    name: name.to_owned(),
                    ..column(WEIGHT, ValueType::Number)
                }],
            };
            let mut hasher = std::hash::DefaultHasher::new();
            op.hash_configuration(&mut hasher);
            std::hash::Hasher::finish(&hasher)
        };
        assert_eq!(configuration_key("weight"), configuration_key("mass"));
    }

    #[test]
    fn each_column_is_read_by_its_id_in_the_schemas_order() {
        let cells = cells(&[
            (WORD, ValueType::Text, &["star", "moon"]),
            (WEIGHT, ValueType::Number, &[" 1.5", "-2"]),
        ]);
        let columns = read(
            &cells,
            &[
                column(WEIGHT, ValueType::Number),
                column(WORD, ValueType::Text),
            ],
        )
        .unwrap();
        assert_eq!(columns[0].elements::<f64>().unwrap(), [1.5, -2.0]);
        let words: Vec<&str> = columns[1].texts().unwrap().iter().collect();
        assert_eq!(words, ["star", "moon"]);
    }

    /// An executable compiled before the column was removed still reads it:
    /// cells nobody wrote, as many as the table has rows.
    #[test]
    fn a_column_the_cells_lack_reads_as_cells_nobody_wrote() {
        let cells = cells(&[(WORD, ValueType::Text, &["star", "moon"])]);
        let columns = read(&cells, &[column(WEIGHT, ValueType::Integer)]).unwrap();
        assert_eq!(columns[0].elements::<i64>().unwrap(), [0, 0]);
    }

    /// An executable compiled before the column was retyped reads its cells,
    /// written for the new type, as cells nobody wrote, rather than failing
    /// until the recompile lands.
    #[test]
    fn a_column_retyped_since_reads_as_cells_nobody_wrote() {
        let cells = cells(&[(WEIGHT, ValueType::Vector2, &["1 2", "3 4"])]);
        let columns = read(&cells, &[column(WEIGHT, ValueType::Number)]).unwrap();
        assert_eq!(columns[0].elements::<f64>().unwrap(), [0.0, 0.0]);
    }

    #[test]
    fn a_bad_cell_is_a_user_error() {
        let cells = cells(&[(WEIGHT, ValueType::Number, &["1", "many"])]);
        let error = read(&cells, &[column(WEIGHT, ValueType::Number)]).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    /// A vector's components are written in one cell, separated by spaces.
    #[test]
    fn a_vector_cell_holds_its_components_separated_by_spaces() {
        let cells = cells(&[(WEIGHT, ValueType::Vector2, &[" 0.5  -1 ", "2 3"])]);
        let columns = read(&cells, &[column(WEIGHT, ValueType::Vector2)]).unwrap();
        assert_eq!(
            columns[0].elements::<[f64; 2]>().unwrap(),
            [[0.5, -1.0], [2.0, 3.0]]
        );
    }

    #[test]
    fn a_vector_cell_of_too_few_components_is_a_user_error() {
        let cells = cells(&[(WEIGHT, ValueType::Vector3, &["1 2"])]);
        let error = read(&cells, &[column(WEIGHT, ValueType::Vector3)]).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    /// Nobody wrote it: opaque black, not transparent.
    #[test]
    fn a_colour_nobody_wrote_has_an_alpha_of_1() {
        let cells = cells(&[(WORD, ValueType::Text, &["star"])]);
        let straight = TableColumn {
            held: LeafType::single(ValueType::Color)
                .with_alpha()
                .column_storage()
                .unwrap(),
            ..column(WEIGHT, ValueType::Color)
        };
        let columns = read(&cells, &[straight]).unwrap();
        assert_eq!(
            columns[0].elements::<StraightSrgbF64>().unwrap(),
            [StraightSrgbF64([0.0, 0.0, 0.0, 1.0])]
        );
    }
}
