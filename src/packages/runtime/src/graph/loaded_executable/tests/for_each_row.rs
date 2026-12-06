//! A body called once per row of the tables an op reads (`OpForEachRow`):
//! each row's call keyed and keeping its state under the row's element id
//! when its table has them, tables paired by them, a shared argument passed
//! to every row.

use super::*;
use crate::operations::{OpForEachRow, OpReadTable, RowArgument, RowTable, TableColumn};
use crate::tables::{ColumnCells, ColumnId, TableCells, TableId};
use slots::ValueType;

const FIRST: TableId = TableId::from_raw(1);
const SECOND: TableId = TableId::from_raw(2);
const ID: ColumnId = ColumnId::from_raw(1);
const VALUE: ColumnId = ColumnId::from_raw(2);
const STATE: StateId = StateId(3);

/// Reads the table `table` from the store: its column `VALUE`, of numbers,
/// then, `with_ids`, its column `ID` of integers.
fn read_table(table: TableId, with_ids: bool) -> Operation {
    let column = |id: ColumnId, value_type| TableColumn {
        id,
        name: id.to_string(),
        encoding: slots::LeafType::single(value_type)
            .column_encoding()
            .unwrap(),
    };
    let mut schema = vec![column(VALUE, ValueType::Number)];
    if with_ids {
        schema.push(column(ID, ValueType::Integer));
    }
    Operation::ReadTable(OpReadTable {
        source: crate::TableCellsSource::Stored {
            table,
            cells_while_absent: std::sync::Arc::default(),
        },
        schema,
    })
}

/// The output `output` of the op at `op`.
fn output(op: usize, output: usize) -> Operand {
    Operand::Op {
        op: OpIndex(op),
        output,
    }
}

/// The table read by the op at `op` (`read_table`): its values per row, its
/// ids naming them when it has some.
fn rows_of(op: usize, wired_into: &str, with_ids: bool) -> (RowArgument, RowTable) {
    (
        RowArgument::Row {
            table: 0,
            column: InputPin::new(output(op, 0)),
        },
        RowTable {
            wired_into: wired_into.to_owned(),
            counted: InputPin::new(output(op, 0)),
            element_ids: with_ids.then_some(InputPin::new(output(op, 1))),
        },
    )
}

/// Calls `body` per row, gathering `columns` columns of numbers, after the
/// ops `before` it: the executable outputs them.
fn for_each_row(
    functions: ExecutableBuilder,
    body: DataFunctionId,
    before: Vec<Operation>,
    arguments: Vec<RowArgument>,
    tables: Vec<RowTable>,
    columns: usize,
    pool: Pool,
) -> Arc<Executable> {
    let at = before.len();
    let mut operations = before;
    operations.push(Operation::ForEachRow(OpForEachRow {
        body,
        arguments,
        tables,
        columns: vec![Encoding::Number(FloatWidth::F64); columns],
        call_site: None,
    }));
    let entry = DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: (0..columns)
            .map(|index| DataFunctionOutput::untyped(output(at, index)))
            .collect(),
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// A body returning its parameters as they are: what each row got.
fn returning_its_parameters(functions: &mut ExecutableBuilder, count: usize) -> DataFunctionId {
    functions
        .add(DataFunctionCode {
            parameters: (0..count)
                .map(|index| (index, Parameter::new(DataType::NUMBER)))
                .collect(),
            outputs: (0..count)
                .map(|index| DataFunctionOutput::untyped(Operand::Parameter(index)))
                .collect(),
            ..DataFunctionCode::default()
        })
        .unwrap()
}

/// `values` as a table's cells, named by `ids` when there are some.
fn cells(values: &[f64], ids: Option<&[i64]>) -> TableCells {
    let column = |value_type, texts| ColumnCells {
        encoding: slots::LeafType::single(value_type)
            .column_encoding()
            .unwrap(),
        texts,
    };
    let mut columns = BTreeMap::from([(
        VALUE,
        column(
            ValueType::Number,
            values.iter().map(ToString::to_string).collect(),
        ),
    )]);
    if let Some(ids) = ids {
        columns.insert(
            ID,
            column(
                ValueType::Integer,
                ids.iter().map(ToString::to_string).collect(),
            ),
        );
    }
    TableCells {
        row_count: values.len(),
        columns,
    }
}

/// Steps a frame and renders it: each column's numbers.
fn numbers(runtime: &mut Runtime, simulation: &mut Simulation) -> Result<Vec<Vec<f64>>> {
    runtime
        .step::<Await>(simulation, &roles_at(size()), None)?
        .into_done()?;
    runtime
        .render::<Await>(simulation, &roles_at(size()), None)?
        .into_done()?
        .into_iter()
        .map(|data| match data {
            Data::Buffer(buffer) => Ok(buffer.elements::<f64>()?.to_vec()),
            other => Err(internal_error!("a column is a buffer, not {other:?}")),
        })
        .collect()
}

/// A body outputting the number its row had the step before, -1 at first:
/// it keeps it in a state.
fn remembering_the_last_value(functions: &mut ExecutableBuilder) -> DataFunctionId {
    let mut seed_pool = Pool::default();
    let minus_one = constant(&mut seed_pool, Value::Number(NumberValue(-1.0)));
    let seed = functions
        .add(DataFunctionCode {
            constants: seed_pool.constants,
            outputs: vec![DataFunctionOutput::untyped(minus_one)],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let mut pool = Pool::default();
    let one = constant(&mut pool, Value::Integer(IntegerValue(1)));
    functions
        .add(DataFunctionCode {
            operations: vec![
                Operation::StateRead(OpStateRead {
                    seed_arguments: Vec::new(),
                    id: STATE,
                    steps_ago: InputPin::new(one),
                    roles: ForwardedRoles::default(),
                }),
                Operation::StateWrite(OpStateWrite {
                    seed_arguments: Vec::new(),
                    id: STATE,
                    next: UntypedInputPin {
                        from: Operand::Parameter(0),
                    },
                }),
            ],
            constants: pool.constants,
            parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER))]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            states: BTreeMap::from([(
                STATE,
                StateDeclaration {
                    data_type: DataType::NUMBER,
                    history_depth: NonZeroUsize::MIN,
                    seed,
                    seeded_together_with: Vec::new(),
                },
            )]),
            ..DataFunctionCode::default()
        })
        .unwrap()
}

/// Sorted, each row keeps the state its element id kept: its call is kept
/// under its id, not under where it falls.
#[test]
fn a_row_s_state_follows_its_element_id_through_a_reorder() {
    let mut functions = ExecutableBuilder::new();
    let body = remembering_the_last_value(&mut functions);
    let (argument, table) = rows_of(0, "value", true);
    let executable = for_each_row(
        functions,
        body,
        vec![read_table(FIRST, true)],
        vec![argument],
        vec![table],
        1,
        Pool::default(),
    );
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable).unwrap();
    simulation
        .tables_mut()
        .set(FIRST, cells(&[10.0, 20.0, 30.0], Some(&[1, 2, 3])));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [[-1.0, -1.0, -1.0]]
    );
    simulation
        .tables_mut()
        .set(FIRST, cells(&[30.0, 10.0, 20.0], Some(&[3, 1, 2])));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [[30.0, 10.0, 20.0]]
    );
}

/// With no element ids, a row is its index: sorted, each row takes the
/// state of the row that was where it now is.
#[test]
fn without_element_ids_a_row_s_state_stays_at_its_index() {
    let mut functions = ExecutableBuilder::new();
    let body = remembering_the_last_value(&mut functions);
    let (argument, table) = rows_of(0, "value", false);
    let executable = for_each_row(
        functions,
        body,
        vec![read_table(FIRST, false)],
        vec![argument],
        vec![table],
        1,
        Pool::default(),
    );
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable).unwrap();
    simulation
        .tables_mut()
        .set(FIRST, cells(&[10.0, 20.0], None));
    numbers(&mut runtime, &mut simulation).unwrap();
    simulation
        .tables_mut()
        .set(FIRST, cells(&[20.0, 10.0], None));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [[10.0, 20.0]]
    );
}

/// A body doubling its row's number.
fn doubling(functions: &mut ExecutableBuilder) -> DataFunctionId {
    functions
        .add(DataFunctionCode {
            operations: vec![Operation::MathExpression(OpMathExpression {
                segments: vec![Segment::Input(0), Segment::Literal(" * 2".to_owned())],
                inputs: vec![InputPin::new(Operand::Parameter(0))],
            })],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::NUMBER))]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        })
        .unwrap()
}

/// A row whose value did not change is not called again: only the row
/// edited runs its body.
#[test]
fn only_the_rows_that_changed_run_their_body_again() {
    let mut functions = ExecutableBuilder::new();
    let body = doubling(&mut functions);
    let (argument, table) = rows_of(0, "value", true);
    let executable = for_each_row(
        functions,
        body,
        vec![read_table(FIRST, true)],
        vec![argument],
        vec![table],
        1,
        Pool::default(),
    );
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable).unwrap();
    simulation
        .tables_mut()
        .set(FIRST, cells(&[1.0, 2.0, 3.0], Some(&[1, 2, 3])));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [[2.0, 4.0, 6.0]]
    );
    simulation
        .tables_mut()
        .set(FIRST, cells(&[1.0, 5.0, 3.0], Some(&[1, 2, 3])));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [[2.0, 10.0, 6.0]]
    );
    let bodies_run = lock(&simulation.state.executed)
        .iter()
        .filter(|(path, _)| !path.is_entry())
        .count();
    assert_eq!(bodies_run, 1);
}

/// Two tables with element ids are paired by them: the first's rows, in
/// its order, each with the second's row of the same id; a row the second
/// lacks is left out.
#[test]
fn two_tables_are_paired_by_their_element_ids() {
    let mut functions = ExecutableBuilder::new();
    let body = returning_its_parameters(&mut functions, 2);
    let (first, first_table) = rows_of(0, "a", true);
    let (RowArgument::Row { column, .. }, second_table) = rows_of(1, "b", true) else {
        unreachable!("rows_of reads a row");
    };
    let second = RowArgument::Row { table: 1, column };
    let executable = for_each_row(
        functions,
        body,
        vec![read_table(FIRST, true), read_table(SECOND, true)],
        vec![first, second],
        vec![first_table, second_table],
        2,
        Pool::default(),
    );
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable).unwrap();
    simulation
        .tables_mut()
        .set(FIRST, cells(&[1.0, 2.0, 3.0], Some(&[1, 2, 3])));
    simulation
        .tables_mut()
        .set(SECOND, cells(&[30.0, 10.0], Some(&[3, 1])));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [[1.0, 3.0], [10.0, 30.0]]
    );
}

/// Without element ids, two tables are paired by index, and must count as
/// many rows.
#[test]
fn two_tables_without_element_ids_must_count_as_many_rows() {
    let mut functions = ExecutableBuilder::new();
    let body = returning_its_parameters(&mut functions, 2);
    let (first, first_table) = rows_of(0, "a", false);
    let (RowArgument::Row { column, .. }, second_table) = rows_of(1, "b", false) else {
        unreachable!("rows_of reads a row");
    };
    let second = RowArgument::Row { table: 1, column };
    let executable = for_each_row(
        functions,
        body,
        vec![read_table(FIRST, false), read_table(SECOND, false)],
        vec![first, second],
        vec![first_table, second_table],
        2,
        Pool::default(),
    );
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable).unwrap();
    simulation.tables_mut().set(FIRST, cells(&[1.0, 2.0], None));
    simulation
        .tables_mut()
        .set(SECOND, cells(&[10.0, 20.0], None));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [[1.0, 2.0], [10.0, 20.0]]
    );
    simulation
        .tables_mut()
        .set(SECOND, cells(&[10.0, 20.0, 30.0], None));
    let error = numbers(&mut runtime, &mut simulation).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
}

/// A value wired whole is passed as it is to every row's call.
#[test]
fn a_shared_argument_is_passed_to_every_row() {
    let mut functions = ExecutableBuilder::new();
    let body = returning_its_parameters(&mut functions, 2);
    let (row, table) = rows_of(0, "a", false);
    let mut pool = Pool::default();
    let shared = constant(&mut pool, Value::Number(NumberValue(7.0)));
    let executable = for_each_row(
        functions,
        body,
        vec![read_table(FIRST, false)],
        vec![row, RowArgument::Shared(UntypedInputPin { from: shared })],
        vec![table],
        2,
        pool,
    );
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable).unwrap();
    simulation
        .tables_mut()
        .set(FIRST, cells(&[1.0, 2.0, 3.0], None));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [[1.0, 2.0, 3.0], [7.0, 7.0, 7.0]]
    );
}

/// No row, no call: empty columns.
#[test]
fn an_empty_table_gives_empty_columns() {
    let mut functions = ExecutableBuilder::new();
    let body = doubling(&mut functions);
    let (argument, table) = rows_of(0, "value", false);
    let executable = for_each_row(
        functions,
        body,
        vec![read_table(FIRST, false)],
        vec![argument],
        vec![table],
        1,
        Pool::default(),
    );
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable).unwrap();
    simulation.tables_mut().set(FIRST, cells(&[], None));
    assert_eq!(
        numbers(&mut runtime, &mut simulation).unwrap(),
        [Vec::<f64>::new()]
    );
}
