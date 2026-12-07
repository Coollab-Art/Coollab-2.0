//! A Table read from the simulation's tables store (`OpReadTable`), keyed
//! by the version its owner moves when the table changes.

use super::*;
use crate::Await;
use crate::tables::{ColumnCells, ColumnId, TableCells, TableCellsSource, TableId};
use slots::ValueType;

const TABLE: TableId = TableId::from_raw(7);
const X: ColumnId = ColumnId::from_raw(1);
const WORD: ColumnId = ColumnId::from_raw(2);

/// An executable outputting the columns `columns` of `TABLE`.
fn reading(columns: &[(ColumnId, ValueType)]) -> Arc<Executable> {
    let schema = columns
        .iter()
        .map(|(id, value_type)| TableColumn {
            id: *id,
            name: id.to_string(),
            held: slots::LeafType::single(*value_type)
                .column_storage()
                .unwrap(),
        })
        .collect();
    let entry = DataFunctionCode {
        operations: vec![Operation::ReadTable(OpReadTable {
            source: TableCellsSource::Stored { table: TABLE },
            schema,
        })],
        outputs: (0..columns.len())
            .map(|output| {
                DataFunctionOutput::untyped(Operand::Op {
                    op: OpIndex(0),
                    output,
                })
            })
            .collect(),
        ..DataFunctionCode::default()
    };
    executable_of(entry)
}

/// Its cells, of a column `X` of numbers and a column `WORD` of text.
fn cells(x: &[&str], words: &[&str]) -> TableCells {
    let column = |value_type, cells: &[&str]| ColumnCells {
        held: slots::LeafType::single(value_type)
            .column_storage()
            .unwrap(),
        texts: cells.iter().map(|cell| (*cell).to_owned()).collect(),
    };
    TableCells {
        row_count: x.len(),
        columns: [
            (X, column(ValueType::Number, x)),
            (WORD, column(ValueType::Text, words)),
        ]
        .into(),
    }
}

/// Steps and renders: each column's buffer.
fn columns(runtime: &mut Runtime, simulation: &mut Simulation) -> Vec<BufferData> {
    step(runtime, simulation);
    runtime
        .render::<Await>(simulation, &roles_at(size()), None)
        .unwrap()
        .into_done()
        .unwrap()
        .into_iter()
        .map(|data| match data {
            Data::Buffer(buffer) => buffer,
            other => panic!("a column is a buffer, not {other:?}"),
        })
        .collect()
}

#[test]
fn an_edit_re_keys_the_table_and_no_edit_reads_nothing_again() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(reading(&[(X, ValueType::Number), (WORD, ValueType::Text)]))
        .unwrap();
    simulation
        .tables_mut()
        .set(TABLE, cells(&["1", "2"], &["star", "moon"]));
    let first = columns(&mut runtime, &mut simulation);
    assert_eq!(first[0].elements::<f64>().unwrap(), [1.0, 2.0]);
    let words: Vec<&str> = first[1].texts().unwrap().iter().collect();
    assert_eq!(words, ["star", "moon"]);

    let again = columns(&mut runtime, &mut simulation);
    assert_eq!(again[0].key(), first[0].key());
    assert_eq!(executed_anywhere(&simulation), 0, "nothing is read again");

    simulation
        .tables_mut()
        .set(TABLE, cells(&["3", "2"], &["star", "moon"]));
    let edited = columns(&mut runtime, &mut simulation);
    assert_ne!(edited[0].key(), first[0].key());
    assert_eq!(edited[0].elements::<f64>().unwrap(), [3.0, 2.0]);
}

/// An executable compiled before a column was removed: it reads cells nobody
/// wrote, with no error, until the recompile lands.
#[test]
fn an_executable_asking_a_column_the_table_lacks_reads_it_as_cells_nobody_wrote() {
    let mut runtime = Runtime::new_headless().unwrap();
    let gone = ColumnId::from_raw(99);
    let mut simulation = runtime
        .instantiate(reading(&[
            (X, ValueType::Number),
            (gone, ValueType::Integer),
        ]))
        .unwrap();
    simulation
        .tables_mut()
        .set(TABLE, cells(&["1", "2"], &["star", "moon"]));
    let columns = columns(&mut runtime, &mut simulation);
    assert_eq!(columns[1].elements::<i64>().unwrap(), [0, 0]);
}

/// The owner fills in every table its executable reads before a frame does: one the store lacks
/// is a bug, never read as some other table.
#[test]
fn a_table_the_store_lacks_is_an_internal_error() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(reading(&[(X, ValueType::Number)]))
        .unwrap();
    let stepped = runtime.step::<Await>(&mut simulation, &roles_at(size()), None);
    assert_eq!(stepped.unwrap_err().kind(), utils::ErrorKind::Internal);
}

/// The tables are the simulation's owner's: a recompile keeps them.
#[test]
fn a_simulation_takes_the_tables_of_the_one_it_replaces() {
    let mut runtime = Runtime::new_headless().unwrap();
    let executable = reading(&[(X, ValueType::Number)]);
    let mut previous = runtime.instantiate(executable.clone()).unwrap();
    previous.tables_mut().set(TABLE, cells(&["5"], &["star"]));
    let mut next = runtime.instantiate(executable).unwrap();
    next.take_state_from(previous).unwrap();
    assert_eq!(
        columns(&mut runtime, &mut next)[0]
            .elements::<f64>()
            .unwrap(),
        [5.0]
    );
}
